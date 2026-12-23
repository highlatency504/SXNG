use std::io::{self, Read, Write};

use super::{
    RunError,
    files::{Files, MAX_TRANSFER_BYTES},
    services::{Clock, PROCESS_SERVICES, Status},
};

const VERSION: u16 = 1;
const MAX_FRAME: usize = 1 + 4 + MAX_TRANSFER_BYTES as usize;
const MAX_REQUESTS: usize = 1024;

const HELLO: u8 = 0;
const CLOCK: u8 = 1;
const FILE_OPEN: u8 = 2;
const FILE_READ: u8 = 3;
const FILE_WRITE: u8 = 4;
const FILE_CLOSE: u8 = 5;
const FINISH: u8 = 6;

pub(super) struct Outcome {
    pub(super) marker: u32,
    pub(super) value: u64,
    pub(super) clock: Clock,
    pub(super) files_closed: usize,
}

pub(super) fn serve(
    mut input: impl Read,
    mut output: impl Write,
    mut files: Files,
) -> Result<Outcome, RunError> {
    let mut frame = Vec::new();
    read_frame(&mut input, &mut frame)?;
    let [HELLO, b'S', b'X', b'N', b'G', version @ ..] = frame.as_slice() else {
        return Err(RunError::Handshake(
            "expected SXNG protocol greeting".into(),
        ));
    };
    let [low, high, mask @ ..] = version else {
        return Err(RunError::Handshake(
            "incomplete SXNG protocol greeting".into(),
        ));
    };
    let version = u16::from_le_bytes([*low, *high]);
    if version != VERSION {
        return Err(RunError::Handshake(format!(
            "unsupported SXNG protocol version {version}"
        )));
    }
    let required = u64::from_le_bytes(
        mask.try_into()
            .map_err(|_| RunError::Handshake("invalid SXNG service mask".into()))?,
    );
    let missing = required & !PROCESS_SERVICES;
    if missing != 0 {
        return Err(RunError::UnavailableServices(missing));
    }
    reply(&mut output, Status::Ok, &PROCESS_SERVICES.to_le_bytes())?;

    let mut clock = Clock::new();
    for _ in 0..MAX_REQUESTS {
        read_frame(&mut input, &mut frame)?;
        match frame.as_slice() {
            [CLOCK] => reply(&mut output, Status::Ok, &clock.sample().to_le_bytes())?,
            [FILE_OPEN, a, b, c, d, name @ ..] => {
                reply_number(
                    &mut output,
                    files.open(name, u32::from_le_bytes([*a, *b, *c, *d])),
                )?;
            }
            [FILE_READ, request @ ..] if request.len() == 8 => {
                let id = u32_at(request, 0);
                let length = u32_at(request, 4);
                if length > MAX_TRANSFER_BYTES {
                    reply(&mut output, Status::InvalidArgument, &[])?;
                    continue;
                }
                let mut bytes = vec![0; length as usize];
                match files.read(id, &mut bytes) {
                    Ok(count) => reply(&mut output, Status::Ok, &bytes[..count])?,
                    Err(status) => reply(&mut output, status, &[])?,
                }
            }
            [FILE_WRITE, a, b, c, d, data @ ..] => {
                let id = u32::from_le_bytes([*a, *b, *c, *d]);
                reply_number(&mut output, files.write(id, data).map(|count| count as u32))?;
            }
            [FILE_CLOSE, request @ ..] if request.len() == 4 => {
                let status = files.close(u32_at(request, 0)).err().unwrap_or(Status::Ok);
                reply(&mut output, status, &[])?;
            }
            [FINISH, payload @ ..] if payload.len() == 12 => {
                let marker = u32_at(payload, 0);
                let value =
                    u64::from_le_bytes(payload[4..].try_into().expect("validated finish record"));
                let files_closed = files.finish();
                reply(&mut output, Status::Ok, &[])?;
                return Ok(Outcome {
                    marker,
                    value,
                    clock,
                    files_closed,
                });
            }
            _ => {
                return Err(RunError::Protocol(
                    "unknown opcode or malformed request".into(),
                ));
            }
        }
    }
    Err(RunError::Protocol("guest request limit exceeded".into()))
}

fn read_frame(input: &mut impl Read, frame: &mut Vec<u8>) -> Result<(), RunError> {
    let mut header = [0; 4];
    input.read_exact(&mut header).map_err(pipe_error)?;
    let length = u32::from_le_bytes(header) as usize;
    if !(1..=MAX_FRAME).contains(&length) {
        return Err(RunError::Protocol("invalid request frame size".into()));
    }
    frame.resize(length, 0);
    input.read_exact(frame).map_err(pipe_error)
}

fn reply_number(output: &mut impl Write, result: Result<u32, Status>) -> Result<(), RunError> {
    match result {
        Ok(value) => reply(output, Status::Ok, &value.to_le_bytes()),
        Err(status) => reply(output, status, &[]),
    }
}

fn reply(output: &mut impl Write, status: Status, payload: &[u8]) -> Result<(), RunError> {
    let length = 4 + payload.len() as u32;
    output
        .write_all(&length.to_le_bytes())
        .and_then(|_| output.write_all(&(status as u32).to_le_bytes()))
        .and_then(|_| output.write_all(payload))
        .and_then(|_| output.flush())
        .map_err(pipe_error)
}

fn pipe_error(error: io::Error) -> RunError {
    RunError::Protocol(format!("guest pipe: {error}"))
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}
