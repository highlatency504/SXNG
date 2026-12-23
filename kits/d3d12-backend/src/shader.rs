use anyhow::{Context, Result, ensure};
use windows::Win32::Graphics::Direct3D::{Fxc::*, ID3DBlob};
use windows::core::s;

pub struct Kernel(Vec<u8>);

impl Kernel {
    pub const WIDTH: usize = 64;

    pub fn bytecode(&self) -> &[u8] {
        &self.0
    }

    pub fn compile() -> Result<Self> {
        let source = include_bytes!("transform.hlsl");
        let mut code = None;
        let mut errors = None;
        let result = unsafe {
            D3DCompile(
                source.as_ptr().cast(),
                source.len(),
                s!("transform.hlsl"),
                None,
                None,
                s!("main"),
                s!("cs_5_1"),
                D3DCOMPILE_ENABLE_STRICTNESS
                    | D3DCOMPILE_OPTIMIZATION_LEVEL3
                    | D3DCOMPILE_WARNINGS_ARE_ERRORS,
                0,
                &mut code,
                Some(&mut errors),
            )
        };
        result.with_context(|| {
            let messages = errors
                .as_ref()
                .and_then(|b| bytes(b).ok())
                .unwrap_or_default();
            format!("compile cs_5_1: {}", String::from_utf8_lossy(messages))
        })?;
        let code = code.context("missing DXBC")?;
        Ok(Self(bytes(&code)?.to_owned()))
    }
}

fn bytes(blob: &ID3DBlob) -> Result<&[u8]> {
    unsafe {
        let ptr = blob.GetBufferPointer().cast::<u8>();
        let len = blob.GetBufferSize();
        ensure!(
            !ptr.is_null() && len <= isize::MAX as usize,
            "invalid shader blob"
        );
        Ok(std::slice::from_raw_parts(ptr, len))
    }
}
