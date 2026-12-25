mod xma {
    pub(crate) struct StreamFormat {
        pub sample_rate: u32,
        pub channels: u8,
    }

    #[derive(Debug, PartialEq, Eq)]
    pub(crate) enum DecoderError {
        Unavailable,
        InvalidData,
        OutputLimit,
        Failure,
    }

    pub(crate) trait PcmDecoder: Send {
        fn decode_packet(
            &mut self,
            packet: &[u8; 2048],
            output: &mut [i16],
        ) -> Result<usize, DecoderError>;
        fn receive(&mut self, output: &mut [i16]) -> Result<usize, DecoderError>;
        fn flush(&mut self, output: &mut [i16]) -> Result<usize, DecoderError>;
        fn reset(&mut self) -> Result<(), DecoderError>;
    }
}

mod xma_codec {
    include!(env!("SXNG_XMA_CODEC_FILE"));
}

use xma::{DecoderError, StreamFormat};
use xma_codec::CodecProvider;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> *mut std::ffi::c_void;
}

fn codec_is_loaded() -> bool {
    let name: Vec<u16> = "sxng-xma-codec.dll".encode_utf16().chain([0]).collect();
    !unsafe { GetModuleHandleW(name.as_ptr()) }.is_null()
}

fn format() -> StreamFormat {
    StreamFormat {
        sample_rate: 48_000,
        channels: 2,
    }
}

fn collect(mut next: impl FnMut(&mut [i16]) -> Result<usize, DecoderError>) -> usize {
    let mut total = 0;
    loop {
        let mut buffer = [123i16; 257];
        let count = next(&mut buffer).unwrap();
        assert!(count <= 256 && count.is_multiple_of(2));
        assert!(buffer[..count].iter().all(|&sample| sample == 0));
        assert!(buffer[count..].iter().all(|&sample| sample == 123));
        total += count;
        assert!(total <= 16_256);
        if count == 0 {
            return total;
        }
    }
}

fn main() {
    let args: Vec<_> = std::env::args_os().collect();
    match args[1].to_str().unwrap() {
        "missing" => {
            assert!(matches!(
                CodecProvider::load(),
                Err(DecoderError::Unavailable)
            ));
            println!(
                "PASS absent sibling plugin stays unavailable even from a populated working directory"
            );
        }
        "present" => {
            assert!(!codec_is_loaded());
            let provider = CodecProvider::load().unwrap();
            assert!(codec_is_loaded());
            assert!(matches!(
                provider.create_decoder(StreamFormat {
                    sample_rate: 1,
                    channels: 2
                }),
                Err(DecoderError::InvalidData)
            ));
            let packet: [u8; 2048] = std::fs::read(&args[2]).unwrap().try_into().unwrap();
            let mut first = provider.create_decoder(format()).unwrap();
            let mut second = provider.create_decoder(format()).unwrap();
            assert!(codec_is_loaded());
            let mut buffer = [123i16; 257];
            assert_eq!(
                first.decode_packet(&[0; 2048], &mut buffer),
                Err(DecoderError::InvalidData)
            );
            assert_eq!(
                first.decode_packet(&packet, &mut buffer[..1]),
                Err(DecoderError::OutputLimit)
            );
            assert_eq!(second.receive(&mut buffer), Ok(0));
            for _ in 0..2 {
                buffer.fill(123);
                let count = first.decode_packet(&packet, &mut buffer).unwrap();
                assert_eq!(count, 256);
                assert!(buffer[..count].iter().all(|&x| x == 0));
                assert_eq!(buffer[count], 123);
                assert_eq!(
                    first.decode_packet(&packet, &mut buffer),
                    Err(DecoderError::OutputLimit)
                );
                let normal = count + collect(|output| first.receive(output));
                assert_eq!(normal, 7040);
                assert_eq!(normal + collect(|output| first.flush(output)), 16_256);
                assert_eq!(
                    first.decode_packet(&packet, &mut buffer),
                    Err(DecoderError::InvalidData)
                );
                assert_eq!(first.reset(), Ok(()));
            }
            assert_eq!(second.flush(&mut buffer), Ok(0));
            drop(first);
            assert!(codec_is_loaded());
            drop(second);
            assert!(codec_is_loaded());
            let third = provider.create_decoder(format()).unwrap();
            drop(provider);
            assert!(codec_is_loaded());
            drop(third);
            assert!(!codec_is_loaded());
            println!(
                "PASS Rust loader and trait decode, pending output, reset, shared provider, independent voices and final unload"
            );
        }
        _ => panic!("expected missing or present"),
    }
}
