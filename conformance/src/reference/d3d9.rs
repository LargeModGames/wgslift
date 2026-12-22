//! FXC `ps_3_0` on Direct3D 9.

use std::mem::ManuallyDrop;

use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Direct3D9::*;
use windows::Win32::Graphics::Direct3D9on12::{D3D9ON12_ARGS, Direct3DCreate9On12Ex};
use windows::Win32::Graphics::Direct3D12::{D3D12CreateDevice, ID3D12Device};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory4};
use windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow;
use windows::core::{BOOL, Error, IUnknown, Interface};

use crate::case::{Address, Case, Dim, Format, Sampler, Scalar, Stage, Texture};
use crate::compare::Tensor;
use crate::gpu::corners;
use crate::layout;
use crate::report::Failure;

use super::compile::{fxc, fxc_case};
use super::{check_dimension, constants9, created};

const FLOAT_REGISTERS: u32 = 224;
const OTHER_REGISTERS: u32 = 16;
/// Position, `TEXCOORD0` to `TEXCOORD7`, `COLOR0` and `COLOR1`.
const ATTRIBUTES: usize = 11;

pub struct D3d9 {
    device: IDirect3DDevice9Ex,
    vertex: IDirect3DVertexShader9,
    layout: IDirect3DVertexDeclaration9,
    /// The WARP device behind Direct3D 9 on 12.
    _d3d12: Option<ID3D12Device>,
}

impl super::Device for D3d9 {
    fn run(&mut self, case: &Case) -> Result<Vec<Tensor>, Failure> {
        let result = self.execute(case);
        // SAFETY: the call only reads the state of the device.
        match unsafe { self.device.CheckDeviceState(GetDesktopWindow()) } {
            Ok(()) => result,
            Err(e) => Err(Failure::lost(format!("device lost: {e}"))),
        }
    }
}

fn failure(error: Error) -> Failure {
    Failure::execution(format!("Direct3D 9: {error}"))
}

/// The semantic of vertex attribute `i`.
fn attribute(i: usize) -> (D3DDECLUSAGE, u8, String) {
    match i {
        0 => (D3DDECLUSAGE_POSITION, 0, "POSITION0".to_string()),
        1..9 => {
            let index = i - 1;
            (
                D3DDECLUSAGE_TEXCOORD,
                index as u8,
                format!("TEXCOORD{index}"),
            )
        }
        _ => {
            let index = i - 9;
            (D3DDECLUSAGE_COLOR, index as u8, format!("COLOR{index}"))
        }
    }
}

impl D3d9 {
    pub fn new(warp: bool) -> Result<D3d9, Error> {
        // SAFETY: the pointers are to locals, and the desktop window always exists.
        unsafe {
            let mut d3d12: Option<ID3D12Device> = None;
            let d3d9 = if warp {
                let factory: IDXGIFactory4 = CreateDXGIFactory1()?;
                let adapter: IDXGIAdapter = factory.EnumWarpAdapter()?;
                D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut d3d12)?;
                let unknown: Option<IUnknown> = d3d12.as_ref().and_then(|d| d.cast().ok());
                let mut arguments = D3D9ON12_ARGS {
                    Enable9On12: true.into(),
                    pD3D12Device: ManuallyDrop::new(unknown),
                    ..Default::default()
                };
                let mut d3d9 = None;
                let result = Direct3DCreate9On12Ex(D3D_SDK_VERSION, &mut arguments, 1, &mut d3d9);
                ManuallyDrop::drop(&mut arguments.pD3D12Device);
                result?;
                created(d3d9)?
            } else {
                Direct3DCreate9Ex(D3D_SDK_VERSION)?
            };
            let window = GetDesktopWindow();
            let mut parameters = D3DPRESENT_PARAMETERS {
                BackBufferWidth: 1,
                BackBufferHeight: 1,
                BackBufferFormat: D3DFMT_UNKNOWN,
                BackBufferCount: 1,
                SwapEffect: D3DSWAPEFFECT_DISCARD,
                hDeviceWindow: window,
                Windowed: true.into(),
                ..Default::default()
            };
            let mut device = None;
            d3d9.CreateDeviceEx(
                D3DADAPTER_DEFAULT,
                D3DDEVTYPE_HAL,
                window,
                D3DCREATE_HARDWARE_VERTEXPROCESSING as u32,
                &mut parameters,
                std::ptr::null_mut(),
                &mut device,
            )?;
            let device = created(device)?;

            let fields: String = (0..ATTRIBUTES)
                .map(|i| format!("float4 v{i} : {};\n", attribute(i).2))
                .collect();
            let source = format!("struct V {{ {fields} }}; V main(V v) {{ return v; }}");
            let code = fxc(&source, "main", "vs_3_0", &[], 0)
                .map_err(|e| Error::new(windows::Win32::Foundation::E_FAIL, e))?;
            let vertex = device.CreateVertexShader(tokens(&code).as_ptr())?;
            let mut elements: Vec<_> = (0..ATTRIBUTES)
                .map(|i| D3DVERTEXELEMENT9 {
                    Stream: 0,
                    Offset: i as u16 * 16,
                    Type: D3DDECLTYPE_FLOAT4.0 as u8,
                    Method: D3DDECLMETHOD_DEFAULT.0 as u8,
                    Usage: attribute(i).0.0 as u8,
                    UsageIndex: attribute(i).1,
                })
                .collect();
            // D3DDECL_END
            elements.push(D3DVERTEXELEMENT9 {
                Stream: 0xff,
                Type: D3DDECLTYPE_UNUSED.0 as u8,
                ..Default::default()
            });
            let layout = device.CreateVertexDeclaration(elements.as_ptr())?;
            Ok(D3d9 {
                device,
                vertex,
                layout,
                _d3d12: d3d12,
            })
        }
    }

    fn execute(&self, case: &Case) -> Result<Vec<Tensor>, Failure> {
        let Stage::Pixel {
            width,
            height,
            targets,
        } = case.stage
        else {
            return Err(Failure::execution(
                "Direct3D 9 has no compute shaders: use the d3d11 or d3d12 reference",
            ));
        };
        let code = fxc_case(case, "ps_3_0")?;
        let constants = constants9::read(&code)?;
        let floats = layout::write(FLOAT_REGISTERS * 16, &constants.floats, &case.uniforms)?;
        let ints = layout::write(OTHER_REGISTERS * 16, &constants.ints, &case.uniforms)?;
        let bools = layout::write(OTHER_REGISTERS * 4, &constants.bools, &case.uniforms)?;
        let mut textures = Vec::new();
        for (name, slot, dim) in &constants.samplers {
            let texture = case.find_texture(name)?;
            check_dimension(name, texture.dim, *dim)?;
            let resource = self.texture(texture).map_err(failure)?;
            textures.push((*slot, resource, case.find_sampler(name)));
        }
        self.draw(
            &code,
            (&floats, &ints, &bools),
            &textures,
            vertices(case, width, height),
            (width, height, targets),
        )
        .map_err(failure)
    }

    fn draw(
        &self,
        code: &[u8],
        (floats, ints, bools): (&[u8], &[u8], &[u8]),
        textures: &[(u32, IDirect3DBaseTexture9, Sampler)],
        vertices: Vec<f32>,
        (width, height, targets): (u32, u32, u32),
    ) -> Result<Vec<Tensor>, Error> {
        let device = &self.device;
        let float: Vec<f32> = tokens(floats).into_iter().map(f32::from_bits).collect();
        let int: Vec<i32> = tokens(ints).into_iter().map(u32::cast_signed).collect();
        let bool: Vec<BOOL> = tokens(bools)
            .into_iter()
            .map(|b| BOOL(b.cast_signed()))
            .collect();
        let format = D3DFMT_A32B32G32R32F;
        let null = std::ptr::null_mut();
        // SAFETY: every array has the length that the call gets, and every resource
        // lives until the end of the function.
        unsafe {
            let shader = device.CreatePixelShader(tokens(code).as_ptr())?;
            let mut surfaces = Vec::new();
            for i in 0..targets {
                let mut surface = None;
                device.CreateRenderTarget(
                    width,
                    height,
                    format,
                    D3DMULTISAMPLE_NONE,
                    0,
                    false,
                    &mut surface,
                    null,
                )?;
                let surface = created(surface)?;
                device.SetRenderTarget(i, &surface)?;
                surfaces.push(surface);
            }
            for i in targets..4 {
                device.SetRenderTarget(i, None)?;
            }
            device.SetDepthStencilSurface(None)?;
            device.SetVertexShader(&self.vertex)?;
            device.SetVertexDeclaration(&self.layout)?;
            device.SetPixelShader(&shader)?;
            device.SetPixelShaderConstantF(0, float.as_ptr(), FLOAT_REGISTERS)?;
            device.SetPixelShaderConstantI(0, int.as_ptr(), OTHER_REGISTERS)?;
            device.SetPixelShaderConstantB(0, bool.as_ptr(), OTHER_REGISTERS)?;
            for (state, value) in [
                (D3DRS_CULLMODE, D3DCULL_NONE.0),
                (D3DRS_ZENABLE, D3DZB_FALSE.0),
                (D3DRS_ALPHABLENDENABLE, 0),
                (D3DRS_ALPHATESTENABLE, 0),
                (D3DRS_SRGBWRITEENABLE, 0),
                (D3DRS_COLORWRITEENABLE, 0xf),
            ] {
                device.SetRenderState(state, value as u32)?;
            }
            for (slot, texture, sampler) in textures {
                device.SetTexture(*slot, texture)?;
                let address = match sampler.address {
                    Address::Wrap => D3DTADDRESS_WRAP,
                    Address::Clamp => D3DTADDRESS_CLAMP,
                    Address::Mirror => D3DTADDRESS_MIRROR,
                };
                let filter = if sampler.linear {
                    D3DTEXF_LINEAR
                } else {
                    D3DTEXF_POINT
                };
                for (state, value) in [
                    (D3DSAMP_ADDRESSU, address.0 as u32),
                    (D3DSAMP_ADDRESSV, address.0 as u32),
                    (D3DSAMP_ADDRESSW, address.0 as u32),
                    (D3DSAMP_MAGFILTER, filter.0 as u32),
                    (D3DSAMP_MINFILTER, filter.0 as u32),
                    (D3DSAMP_MIPFILTER, filter.0 as u32),
                    (D3DSAMP_SRGBTEXTURE, 0),
                ] {
                    device.SetSamplerState(*slot, state, value)?;
                }
            }
            let clear = D3DCLEAR_TARGET as u32;
            device.Clear(0, std::ptr::null(), clear, 0, 1.0, 0)?;
            device.BeginScene()?;
            let drawn = device.DrawPrimitiveUP(
                D3DPT_TRIANGLELIST,
                1,
                vertices.as_ptr().cast(),
                ATTRIBUTES as u32 * 16,
            );
            device.EndScene()?;
            drawn?;
            for (slot, ..) in textures {
                device.SetTexture(*slot, None)?;
            }

            let mut result = Vec::new();
            for (i, surface) in (0..).zip(&surfaces) {
                let mut copy = None;
                device.CreateOffscreenPlainSurface(
                    width,
                    height,
                    format,
                    D3DPOOL_SYSTEMMEM,
                    &mut copy,
                    null,
                )?;
                let copy = created(copy)?;
                device.GetRenderTargetData(surface, &copy)?;
                let mut locked = D3DLOCKED_RECT::default();
                copy.LockRect(&mut locked, std::ptr::null(), D3DLOCK_READONLY as u32)?;
                let mut words = Vec::new();
                for y in 0..height as usize {
                    let row = locked.pBits.cast::<u8>().add(y * locked.Pitch as usize);
                    let row = std::slice::from_raw_parts(row.cast::<u32>(), width as usize * 4);
                    words.extend_from_slice(row);
                }
                copy.UnlockRect()?;
                result.push(Tensor::image(i, width, height, Scalar::F32, 0b1111, words));
            }
            Ok(result)
        }
    }

    fn texture(&self, texture: &Texture) -> Result<IDirect3DBaseTexture9, Error> {
        let format = match texture.format {
            Format::Rgba8 => D3DFMT_A8R8G8B8,
            Format::Rgba16f => D3DFMT_A16B16G16R16F,
            Format::Rgba32f => D3DFMT_A32B32G32R32F,
            Format::Rg32f => D3DFMT_G32R32F,
            Format::R32f => D3DFMT_R32F,
            _ => {
                return Err(Error::new(
                    windows::Win32::Foundation::E_INVALIDARG,
                    "Direct3D 9 has no integer or depth texture here",
                ));
            }
        };
        let [width, height, depth] = texture.size;
        let (mips, usage) = (texture.mips, D3DUSAGE_DYNAMIC as u32);
        let null = std::ptr::null_mut();
        // SAFETY: each copy stays inside the locked level.
        unsafe {
            match texture.dim {
                Dim::Cube => {
                    let mut out = None;
                    self.device.CreateCubeTexture(
                        width,
                        mips,
                        usage,
                        format,
                        D3DPOOL_DEFAULT,
                        &mut out,
                        null,
                    )?;
                    let out = created(out)?;
                    for level in texture.levels() {
                        let face = D3DCUBEMAP_FACES(level.layer.cast_signed());
                        let mut locked = D3DLOCKED_RECT::default();
                        out.LockRect(face, level.mip, &mut locked, std::ptr::null(), 0)?;
                        let pitch = [locked.Pitch, 0];
                        fill(texture.format, &level, locked.pBits.cast(), pitch);
                        out.UnlockRect(face, level.mip)?;
                    }
                    out.cast()
                }
                Dim::D3 => {
                    let mut out = None;
                    self.device.CreateVolumeTexture(
                        width,
                        height,
                        depth,
                        mips,
                        usage,
                        format,
                        D3DPOOL_DEFAULT,
                        &mut out,
                        null,
                    )?;
                    let out = created(out)?;
                    for level in texture.levels() {
                        let mut locked = D3DLOCKED_BOX::default();
                        out.LockBox(level.mip, &mut locked, std::ptr::null(), 0)?;
                        let pitch = [locked.RowPitch, locked.SlicePitch];
                        fill(texture.format, &level, locked.pBits.cast(), pitch);
                        out.UnlockBox(level.mip)?;
                    }
                    out.cast()
                }
                Dim::D1 | Dim::D2 | Dim::D2Array => {
                    let mut out = None;
                    self.device.CreateTexture(
                        width,
                        height,
                        mips,
                        usage,
                        format,
                        D3DPOOL_DEFAULT,
                        &mut out,
                        null,
                    )?;
                    let out = created(out)?;
                    for level in texture.levels() {
                        let mut locked = D3DLOCKED_RECT::default();
                        out.LockRect(level.mip, &mut locked, std::ptr::null(), 0)?;
                        let pitch = [locked.Pitch, 0];
                        fill(texture.format, &level, locked.pBits.cast(), pitch);
                        out.UnlockRect(level.mip)?;
                    }
                    out.cast()
                }
            }
        }
    }
}

/// Copies a level into locked memory with the given row and slice pitch.
///
/// # Safety
/// `to` points at a locked level of the size and format of `level`.
unsafe fn fill(format: Format, level: &crate::data::Level, to: *mut u8, pitch: [i32; 2]) {
    let mut bytes = level.bytes.clone();
    if format == Format::Rgba8 {
        // Direct3D 9 stores blue first.
        for texel in bytes.as_chunks_mut::<4>().0 {
            texel.swap(0, 2);
        }
    }
    let row = (level.size[0] * format.texel_bytes()) as usize;
    for (i, source) in bytes.chunks(row).enumerate() {
        let (z, y) = (i / level.size[1] as usize, i % level.size[1] as usize);
        let at = z * pitch[1] as usize + y * pitch[0] as usize;
        // SAFETY: row `y` of slice `z` is inside the level.
        unsafe { std::ptr::copy_nonoverlapping(source.as_ptr(), to.add(at), row) };
    }
}

fn tokens(bytes: &[u8]) -> Vec<u32> {
    let words = bytes.as_chunks::<4>().0;
    words.iter().map(|b| u32::from_le_bytes(*b)).collect()
}

/// The full-screen triangle. Direct3D 9 has pixel centres at whole numbers, so it
/// moves by half a pixel to cover the same samples as the later APIs.
fn vertices(case: &Case, width: u32, height: u32) -> Vec<f32> {
    let half = [-1.0 / width as f32, 1.0 / height as f32];
    let inputs: Vec<_> = (1..ATTRIBUTES)
        .map(|i| corners(case.input(&attribute(i).2)))
        .collect();
    let mut vertices = Vec::new();
    for (i, [x, y]) in [[-1.0, 1.0], [3.0, 1.0], [-1.0, -3.0]]
        .into_iter()
        .enumerate()
    {
        vertices.extend([x + half[0], y + half[1], 0.5, 1.0]);
        for input in &inputs {
            vertices.extend(input[i]);
        }
    }
    vertices
}
