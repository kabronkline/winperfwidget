//! Draws what egui has laid out, with Direct3D 11. eframe draws with OpenGL, which takes twice the memory with
//! NVIDIA's driver: 42 MB instead of 21 MB for a small window, and 95 MB the first time a new version starts.

use egui::epaint::{ImageData, ImageDelta, Primitive, Vertex};
use egui::{ClippedPrimitive, TextureId, TexturesDelta};
use std::collections::HashMap;
use std::mem::{offset_of, size_of, size_of_val};
use windows::core::{s, w, Interface, Result, PCSTR};
use windows::Win32::Foundation::{FreeLibrary, E_FAIL, HMODULE, HWND, RECT};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

const SHADER: &str = "
cbuffer Screen : register(b0) { float2 size; };
Texture2D image : register(t0);
SamplerState linear_clamp : register(s0);
struct Pixel { float4 pos : SV_POSITION; float2 uv : TEXCOORD0; float4 color : COLOR0; };
Pixel vertex(float2 pos : POSITION, float2 uv : TEXCOORD0, float4 color : COLOR0) {
    Pixel p;
    p.pos = float4(pos.x * 2 / size.x - 1, 1 - pos.y * 2 / size.y, 0, 1);
    p.uv = uv;
    p.color = color;
    return p;
}
float4 pixel(Pixel p) : SV_TARGET { return p.color * image.Sample(linear_clamp, p.uv); }
";

pub struct Painter {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    swap_chain: Option<IDXGISwapChain1>,
    /// Keeps a see-through window on the screen.
    composition: Option<(IDCompositionDevice, IDCompositionTarget, IDCompositionVisual)>,
    target: Option<ID3D11RenderTargetView>,
    size: [u32; 2],
    screen: ID3D11Buffer,
    vertices: GrowingBuffer,
    indices: GrowingBuffer,
    textures: HashMap<TextureId, (ID3D11Texture2D, ID3D11ShaderResourceView)>,
}

/// A buffer that is filled anew for each picture.
struct GrowingBuffer {
    kind: D3D11_BIND_FLAG,
    buffer: Option<ID3D11Buffer>,
    bytes: usize,
}

impl Painter {
    pub fn new(hwnd: HWND, size: [u32; 2], transparent: bool) -> Result<Self> {
        unsafe {
            // Software drawing is for a PC without a graphics driver, such as a virtual machine.
            let (device, context) = create_device(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| create_device(D3D_DRIVER_TYPE_WARP))?;
            let dxgi: IDXGIDevice1 = device.cast()?;
            dxgi.SetMaximumFrameLatency(1)?;
            let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            let description = DXGI_SWAP_CHAIN_DESC1 {
                Width: size[0].max(1),
                Height: size[1].max(1),
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: if transparent { DXGI_SCALING_STRETCH } else { DXGI_SCALING_NONE },
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: if transparent { DXGI_ALPHA_MODE_PREMULTIPLIED } else { DXGI_ALPHA_MODE_IGNORE },
                ..Default::default()
            };
            let (swap_chain, composition) = if transparent {
                let swap_chain = factory.CreateSwapChainForComposition(&device, &description, None)?;
                let desktop: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
                let target = desktop.CreateTargetForHwnd(hwnd, true)?;
                let visual = desktop.CreateVisual()?;
                visual.SetContent(&swap_chain)?;
                target.SetRoot(&visual)?;
                desktop.Commit()?;
                (swap_chain, Some((desktop, target, visual)))
            } else {
                (factory.CreateSwapChainForHwnd(&device, hwnd, &description, None, None)?, None)
            };
            let _ = factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER);

            let screen = buffer(&device, D3D11_BIND_CONSTANT_BUFFER, 16)?;
            set_up(&device, &context, &screen)?;
            Ok(Self {
                device,
                context,
                swap_chain: Some(swap_chain),
                composition,
                target: None,
                size: [size[0].max(1), size[1].max(1)],
                screen,
                vertices: GrowingBuffer { kind: D3D11_BIND_VERTEX_BUFFER, buffer: None, bytes: 0 },
                indices: GrowingBuffer { kind: D3D11_BIND_INDEX_BUFFER, buffer: None, bytes: 0 },
                textures: HashMap::new(),
            })
        }
    }

    /// Lets go of the window, which can have only one painter at a time.
    pub fn close(&mut self) {
        self.target = None;
        self.composition = None;
        self.swap_chain = None;
        unsafe {
            self.context.ClearState();
            self.context.Flush();
        }
    }

    /// Takes over new and changed textures, which has to happen even when nothing is drawn.
    pub fn update_textures(&mut self, delta: &TexturesDelta) -> Result<()> {
        for (id, image) in &delta.set {
            unsafe { self.set_texture(*id, image)? };
        }
        Ok(())
    }

    pub fn paint(&mut self, primitives: &[ClippedPrimitive], size: [u32; 2], pixels_per_point: f32) -> Result<()> {
        let meshes: Vec<_> = primitives
            .iter()
            .filter_map(|p| match &p.primitive {
                Primitive::Mesh(mesh) if !mesh.indices.is_empty() => Some((p.clip_rect, mesh)),
                _ => None,
            })
            .collect();
        unsafe {
            let context = &self.context;
            let swap_chain = self.swap_chain.as_ref().ok_or(E_FAIL)?;
            if self.size != size {
                self.target = None;
                context.OMSetRenderTargets(None, None);
                swap_chain.ResizeBuffers(0, size[0], size[1], DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
                self.size = size;
            }
            if self.target.is_none() {
                let back: ID3D11Texture2D = swap_chain.GetBuffer(0)?;
                self.device.CreateRenderTargetView(&back, None, Some(&mut self.target))?;
            }
            // Showing a picture takes the target away again.
            context.OMSetRenderTargets(Some(std::slice::from_ref(&self.target)), None);
            context.ClearRenderTargetView(self.target.as_ref().ok_or(E_FAIL)?, &[0.0; 4]);

            let points = [size[0] as f32 / pixels_per_point, size[1] as f32 / pixels_per_point, 0.0, 0.0];
            fill(context, &self.screen, [&points[..]].into_iter())?;
            self.vertices.fill(&self.device, context, meshes.iter().map(|m| &m.1.vertices[..]))?;
            self.indices.fill(&self.device, context, meshes.iter().map(|m| &m.1.indices[..]))?;
            context.IASetVertexBuffers(0, 1, Some(&self.vertices.buffer), Some(&(size_of::<Vertex>() as u32)), Some(&0));
            context.IASetIndexBuffer(self.indices.buffer.as_ref(), DXGI_FORMAT_R32_UINT, 0);
            let viewport = D3D11_VIEWPORT { Width: size[0] as f32, Height: size[1] as f32, MaxDepth: 1.0, ..Default::default() };
            context.RSSetViewports(Some(&[viewport]));

            let (mut first_vertex, mut first_index) = (0, 0);
            for (clip, mesh) in meshes {
                let pixel = |points: f32, limit: u32| ((points * pixels_per_point).round() as i32).clamp(0, limit as i32);
                let clip = RECT {
                    left: pixel(clip.min.x, size[0]),
                    top: pixel(clip.min.y, size[1]),
                    right: pixel(clip.max.x, size[0]),
                    bottom: pixel(clip.max.y, size[1]),
                };
                if let Some((_, view)) = self.textures.get(&mesh.texture_id).filter(|_| clip.right > clip.left && clip.bottom > clip.top) {
                    context.RSSetScissorRects(Some(&[clip]));
                    context.PSSetShaderResources(0, Some(&[Some(view.clone())]));
                    context.DrawIndexed(mesh.indices.len() as u32, first_index, first_vertex);
                }
                first_vertex += mesh.vertices.len() as i32;
                first_index += mesh.indices.len() as u32;
            }
        }
        Ok(())
    }

    /// Shows the picture and forgets the textures that are not needed any more.
    pub fn present(&mut self, delta: &TexturesDelta) -> Result<()> {
        let shown = unsafe { self.swap_chain.as_ref().ok_or(E_FAIL)?.Present(1, DXGI_PRESENT(0)) };
        self.free_textures(delta);
        shown.ok()
    }

    pub fn free_textures(&mut self, delta: &TexturesDelta) {
        for id in &delta.free {
            self.textures.remove(id);
        }
    }

    unsafe fn set_texture(&mut self, id: TextureId, delta: &ImageDelta) -> Result<()> {
        let pixels = match &delta.image {
            ImageData::Color(image) => image.pixels.clone(),
            ImageData::Font(image) => image.srgba_pixels(None).collect(),
        };
        let [width, height] = delta.image.size().map(|n| n as u32);
        if let Some([x, y]) = delta.pos.map(|p| p.map(|n| n as u32)) {
            if let Some((texture, _)) = self.textures.get(&id) {
                let part = D3D11_BOX { left: x, top: y, front: 0, right: x + width, bottom: y + height, back: 1 };
                self.context.UpdateSubresource(texture, 0, Some(&part), pixels.as_ptr().cast(), width * 4, 0);
            }
            return Ok(());
        }
        let description = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let data = D3D11_SUBRESOURCE_DATA { pSysMem: pixels.as_ptr().cast(), SysMemPitch: width * 4, SysMemSlicePitch: 0 };
        let (mut texture, mut view) = (None, None);
        self.device.CreateTexture2D(&description, Some(&data), Some(&mut texture))?;
        let texture = texture.ok_or(E_FAIL)?;
        self.device.CreateShaderResourceView(&texture, None, Some(&mut view))?;
        self.textures.insert(id, (texture, view.ok_or(E_FAIL)?));
        Ok(())
    }
}

impl GrowingBuffer {
    unsafe fn fill<'a, T: Copy + 'a>(&mut self, device: &ID3D11Device, context: &ID3D11DeviceContext, parts: impl Iterator<Item = &'a [T]> + Clone) -> Result<()> {
        let bytes = parts.clone().map(size_of_val).sum::<usize>();
        if bytes > self.bytes {
            self.bytes = bytes.next_power_of_two();
            self.buffer = Some(buffer(device, self.kind, self.bytes)?);
        }
        match &self.buffer {
            Some(buffer) if bytes > 0 => fill(context, buffer, parts),
            _ => Ok(()),
        }
    }
}

unsafe fn buffer(device: &ID3D11Device, kind: D3D11_BIND_FLAG, bytes: usize) -> Result<ID3D11Buffer> {
    let description = D3D11_BUFFER_DESC {
        ByteWidth: bytes as u32,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: kind.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        ..Default::default()
    };
    let mut buffer = None;
    device.CreateBuffer(&description, None, Some(&mut buffer))?;
    Ok(buffer.ok_or(E_FAIL)?)
}

/// Writes the parts one after the other. The buffer has to be large enough for all of them.
unsafe fn fill<'a, T: Copy + 'a>(context: &ID3D11DeviceContext, buffer: &ID3D11Buffer, parts: impl Iterator<Item = &'a [T]>) -> Result<()> {
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    context.Map(buffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
    let mut to = mapped.pData as *mut T;
    for part in parts {
        to.copy_from_nonoverlapping(part.as_ptr(), part.len());
        to = to.add(part.len());
    }
    context.Unmap(buffer, 0);
    Ok(())
}

unsafe fn create_device(kind: D3D_DRIVER_TYPE) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let (mut device, mut context) = (None, None);
    // Everything happens on one thread, so neither Windows nor the driver has to prepare for more.
    let flags = D3D11_CREATE_DEVICE_SINGLETHREADED | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS;
    let levels = [D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_0];
    D3D11CreateDevice(None, kind, HMODULE::default(), flags, Some(&levels), D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut context))?;
    Ok((device.ok_or(E_FAIL)?, context.ok_or(E_FAIL)?))
}

/// Everything that stays the same from picture to picture.
unsafe fn set_up(device: &ID3D11Device, context: &ID3D11DeviceContext, screen: &ID3D11Buffer) -> Result<()> {
    let (vertex_code, pixel_code) = compile_shaders()?;
    let (mut vertex_shader, mut pixel_shader, mut layout) = (None, None, None);
    device.CreateVertexShader(&vertex_code, None, Some(&mut vertex_shader))?;
    device.CreatePixelShader(&pixel_code, None, Some(&mut pixel_shader))?;
    let input = |name: PCSTR, format: DXGI_FORMAT, offset: usize| D3D11_INPUT_ELEMENT_DESC {
        SemanticName: name,
        Format: format,
        AlignedByteOffset: offset as u32,
        InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
        ..Default::default()
    };
    let inputs = [
        input(s!("POSITION"), DXGI_FORMAT_R32G32_FLOAT, offset_of!(Vertex, pos)),
        input(s!("TEXCOORD"), DXGI_FORMAT_R32G32_FLOAT, offset_of!(Vertex, uv)),
        input(s!("COLOR"), DXGI_FORMAT_R8G8B8A8_UNORM, offset_of!(Vertex, color)),
    ];
    device.CreateInputLayout(&inputs, &vertex_code, Some(&mut layout))?;

    let mut blend = D3D11_BLEND_DESC::default();
    // The colors are multiplied by their opacity already.
    blend.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
        BlendEnable: true.into(),
        SrcBlend: D3D11_BLEND_ONE,
        DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
        BlendOp: D3D11_BLEND_OP_ADD,
        SrcBlendAlpha: D3D11_BLEND_INV_DEST_ALPHA,
        DestBlendAlpha: D3D11_BLEND_ONE,
        BlendOpAlpha: D3D11_BLEND_OP_ADD,
        RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
    };
    let raster = D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, ScissorEnable: true.into(), ..Default::default() };
    let sampler = D3D11_SAMPLER_DESC {
        Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
        AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
        ComparisonFunc: D3D11_COMPARISON_ALWAYS,
        ..Default::default()
    };
    let (mut blend_state, mut raster_state, mut sampler_state) = (None, None, None);
    device.CreateBlendState(&blend, Some(&mut blend_state))?;
    device.CreateRasterizerState(&raster, Some(&mut raster_state))?;
    device.CreateSamplerState(&sampler, Some(&mut sampler_state))?;

    context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    context.IASetInputLayout(layout.as_ref());
    context.VSSetShader(vertex_shader.as_ref(), None);
    context.VSSetConstantBuffers(0, Some(&[Some(screen.clone())]));
    context.PSSetShader(pixel_shader.as_ref(), None);
    context.PSSetSamplers(0, Some(&[sampler_state]));
    context.OMSetBlendState(blend_state.as_ref(), None, u32::MAX);
    context.RSSetState(raster_state.as_ref());
    Ok(())
}

/// Compiles both shaders with the compiler that comes with Windows, and unloads it again.
unsafe fn compile_shaders() -> Result<(Vec<u8>, Vec<u8>)> {
    let module = LoadLibraryExW(w!("d3dcompiler_47.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)?;
    type Compile = unsafe extern "system" fn(
        *const u8, usize, PCSTR, *const D3D_SHADER_MACRO, *const u8, PCSTR, PCSTR, u32, u32, *mut Option<ID3DBlob>, *mut Option<ID3DBlob>,
    ) -> windows::core::HRESULT;
    let compile = GetProcAddress(module, s!("D3DCompile")).ok_or(E_FAIL)?;
    let compile: Compile = std::mem::transmute(compile);
    let run = |entry: PCSTR, target: PCSTR| -> Result<Vec<u8>> {
        let (mut code, mut errors) = (None, None);
        compile(SHADER.as_ptr(), SHADER.len(), PCSTR::null(), std::ptr::null(), std::ptr::null(), entry, target, 0, 0, &mut code, &mut errors).ok()?;
        let code: ID3DBlob = code.ok_or(E_FAIL)?;
        Ok(std::slice::from_raw_parts(code.GetBufferPointer() as *const u8, code.GetBufferSize()).to_vec())
    };
    let both = (run(s!("vertex"), s!("vs_4_0")), run(s!("pixel"), s!("ps_4_0")));
    let _ = FreeLibrary(module);
    Ok((both.0?, both.1?))
}
