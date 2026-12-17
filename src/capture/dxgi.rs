use std::collections::HashMap;

use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_STAGING, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::{DXGI_OUTDUPL_FRAME_INFO, IDXGIOutput1, IDXGIResource};
use windows::core::Interface;

use crate::gpu::GpuContext;

/// Attempts DXGI Desktop Duplication for all attached outputs on the primary adapter.
/// Returns a map from monitor device name (e.g. `\\.\DISPLAY1`) to tightly packed BGRA8 pixels.
/// Any output that fails (RDP, elevated desktop, transient timeout) is omitted so the caller
/// seamlessly falls back to GDI `BitBlt`.
pub fn capture_outputs_dxgi(gpu: &GpuContext) -> HashMap<String, Vec<u8>> {
    let mut results = HashMap::new();
    let Ok(adapter) = (unsafe { gpu.dxgi_device.GetAdapter() }) else {
        return results;
    };

    let mut idx = 0u32;
    while let Ok(output) = unsafe { adapter.EnumOutputs(idx) } {
        idx += 1;
        let Ok(desc) = (unsafe { output.GetDesc() }) else {
            continue;
        };
        if !desc.AttachedToDesktop.as_bool() {
            continue;
        }
        let end = desc
            .DeviceName
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(desc.DeviceName.len());
        let dev_name = String::from_utf16_lossy(&desc.DeviceName[..end]);

        let Ok(output1) = output.cast::<IDXGIOutput1>() else {
            continue;
        };
        if let Some(bgra) = capture_single_output_dxgi(gpu, &output1) {
            results.insert(dev_name, bgra);
        }
    }
    results
}

fn capture_single_output_dxgi(gpu: &GpuContext, output1: &IDXGIOutput1) -> Option<Vec<u8>> {
    let dupl = unsafe { output1.DuplicateOutput(&gpu.d3d_device).ok()? };

    // On a freshly created OutputDuplication, the first AcquireNextFrame often returns S_OK
    // with LastPresentTime == 0 (no desktop frame presented yet -> all-black texture).
    // Only accept frames with LastPresentTime != 0; otherwise release and fall back to GDI BitBlt.
    let mut acquired_tex: Option<ID3D11Texture2D> = None;
    for attempt in 0..3 {
        let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;
        let timeout_ms = if attempt == 0 { 60 } else { 30 };
        let hr = unsafe { dupl.AcquireNextFrame(timeout_ms, &mut frame_info, &mut resource) };
        if hr.is_err() {
            continue;
        }
        if frame_info.LastPresentTime != 0
            && let Some(res) = resource
            && let Ok(tex) = res.cast::<ID3D11Texture2D>()
        {
            acquired_tex = Some(tex);
            break;
        }
        unsafe {
            let _ = dupl.ReleaseFrame();
        }
    }

    let tex = acquired_tex?;
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { tex.GetDesc(&mut desc) };
    if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
        unsafe {
            let _ = dupl.ReleaseFrame();
        }
        return None;
    }

    let staging_desc = D3D11_TEXTURE2D_DESC {
        Width: desc.Width,
        Height: desc.Height,
        MipLevels: 1,
        ArraySize: 1,
        Format: desc.Format,
        SampleDesc: desc.SampleDesc,
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };

    let mut staging: Option<ID3D11Texture2D> = None;
    let create_ok = unsafe {
        gpu.d3d_device
            .CreateTexture2D(&staging_desc, None, Some(&mut staging))
            .is_ok()
    };
    if !create_ok {
        unsafe {
            let _ = dupl.ReleaseFrame();
        }
        return None;
    }
    let staging = staging?;

    unsafe {
        gpu.d3d_context.CopyResource(&staging, &tex);
        let _ = dupl.ReleaseFrame();
    }

    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    if unsafe {
        gpu.d3d_context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .is_err()
    } {
        return None;
    }

    let w = desc.Width as usize;
    let h = desc.Height as usize;
    let row_pitch = mapped.RowPitch as usize;
    let mut bgra = vec![0u8; w * h * 4];
    unsafe {
        let src_base = mapped.pData as *const u8;
        for y in 0..h {
            let src = std::slice::from_raw_parts(src_base.add(y * row_pitch), w * 4);
            let dst = &mut bgra[y * w * 4..(y + 1) * w * 4];
            dst.copy_from_slice(src);
            // Force opaque alpha = 255 for clean Direct2D compositing.
            for px in dst.chunks_exact_mut(4) {
                px[3] = 255;
            }
        }
        gpu.d3d_context.Unmap(&staging, 0);
    }

    Some(bgra)
}
