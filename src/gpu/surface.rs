use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
    ID2D1Bitmap1, ID2D1DeviceContext,
};
use windows::Win32::Graphics::DirectComposition::{IDCompositionTarget, IDCompositionVisual};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGISurface,
    IDXGISwapChain1,
};
use windows::core::Result;

use crate::gpu::context::GpuContext;

pub struct GpuSurface {
    pub swap_chain: IDXGISwapChain1,
    pub _dcomp_target: IDCompositionTarget,
    pub _dcomp_visual: IDCompositionVisual,
    pub d2d_ctx: ID2D1DeviceContext,
    pub target_bitmap: Option<ID2D1Bitmap1>,
    pub width: u32,
    pub height: u32,
}

impl GpuSurface {
    pub fn create(gpu: &GpuContext, hwnd: HWND, width: u32, height: u32) -> Result<Self> {
        let w = width.max(1);
        let h = height.max(1);

        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: w,
            Height: h,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Flags: 0,
        };

        let swap_chain = unsafe {
            gpu.dxgi_factory
                .CreateSwapChainForComposition(&gpu.dxgi_device, &desc, None)?
        };

        let dcomp_target = unsafe { gpu.dcomp_device.CreateTargetForHwnd(hwnd, true)? };
        let dcomp_visual = unsafe { gpu.dcomp_device.CreateVisual()? };
        unsafe {
            dcomp_visual.SetContent(&swap_chain)?;
            dcomp_target.SetRoot(&dcomp_visual)?;
            gpu.dcomp_device.Commit()?;
        }

        let d2d_ctx = gpu.create_device_context()?;
        let mut surface = Self {
            swap_chain,
            _dcomp_target: dcomp_target,
            _dcomp_visual: dcomp_visual,
            d2d_ctx,
            target_bitmap: None,
            width: w,
            height: h,
        };
        surface.bind_backbuffer()?;
        Ok(surface)
    }

    fn bind_backbuffer(&mut self) -> Result<()> {
        let backbuffer: IDXGISurface = unsafe { self.swap_chain.GetBuffer(0)? };
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            ..Default::default()
        };
        let bmp = unsafe { self.d2d_ctx.CreateBitmapFromDxgiSurface(&backbuffer, Some(&props))? };
        unsafe {
            self.d2d_ctx.SetTarget(&bmp);
            self.d2d_ctx.SetDpi(96.0, 96.0);
        }
        self.target_bitmap = Some(bmp);
        Ok(())
    }

    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        let w = width.max(1);
        let h = height.max(1);
        if w == self.width && h == self.height {
            return Ok(());
        }
        unsafe {
            self.d2d_ctx.SetTarget(None);
        }
        self.target_bitmap = None;
        unsafe {
            self.swap_chain.ResizeBuffers(
                2,
                w,
                h,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_SWAP_CHAIN_FLAG(0),
            )?;
        }
        self.width = w;
        self.height = h;
        self.bind_backbuffer()
    }

    pub fn present(&self, sync_interval: u32) -> Result<()> {
        unsafe { self.swap_chain.Present(sync_interval, DXGI_PRESENT(0)).ok() }
    }
}
