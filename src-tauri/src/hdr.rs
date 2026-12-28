//! Windows Desktop Duplication supplies linear scRGB in FP16, with 1.0 equal to 80 nits.
//! Work in linear Rec.709 until the output transfer function, before the NV12 video processor.
use windows::core::{s, PCSTR};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;

const SHADER: &str = r#"
Texture2D<float4> desktop : register(t0);
RWTexture2D<float4> sdr : register(u0);

[numthreads(16, 16, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    uint w, h;
    sdr.GetDimensions(w, h);
    if (id.x >= w || id.y >= h) return;

    // scRGB shares Rec.709 primaries. Clip out-of-gamut negative components.
    float3 rgb = max(desktop.Load(int3(id.xy, 0)).rgb, 0.0) / SDR_WHITE;
    // Preserve shadows and midtones. A continuous, unit-slope shoulder rolls highlights
    // toward white. Scale all channels together to preserve hue and avoid channel clipping.
    float peak = max(rgb.r, max(rgb.g, rgb.b));
    if (peak > 0.75) {
        float mapped = 1.0 - 0.0625 / (peak - 0.5);
        rgb *= mapped / peak;
    }
    float3 encoded = lerp(4.5 * rgb, 1.099 * pow(rgb, 0.45) - 0.099, step(0.018, rgb));
    sdr[id.xy] = float4(saturate(encoded), 1.0);
}
"#;

fn compile(white: u32) -> Result<Vec<u8>, String> {
    let source = format!("#define SDR_WHITE {:.6}\n{SHADER}", white.max(1) as f32 / 1000.0);
    let mut blob = None;
    let mut errors = None;
    unsafe {
        D3DCompile(source.as_ptr().cast(), source.len(), PCSTR::null(), None, None,
            s!("main"), s!("cs_5_0"), 0, 0, &mut blob, Some(&mut errors))
            .map_err(|e| {
                let message = errors.map(|b| {
                    let data = std::slice::from_raw_parts(b.GetBufferPointer().cast::<u8>(), b.GetBufferSize());
                    String::from_utf8_lossy(data).into_owned()
                }).unwrap_or_default();
                format!("HDR shader compilation failed: {e} {message}")
            })?;
        let blob = blob.ok_or("Missing HDR shader bytecode")?;
        Ok(std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize()).to_vec())
    }
}

pub struct ToneMap {
    pub output: ID3D11Texture2D,
    shader: ID3D11ComputeShader,
    input: ID3D11ShaderResourceView,
    target: ID3D11UnorderedAccessView,
    groups: (u32, u32),
}

impl ToneMap {
    pub fn new(device: &ID3D11Device, desktop: &ID3D11Texture2D, w: u32, h: u32, white: u32) -> Result<Self, String> {
        let code = compile(white)?;
        let output = crate::gpuscale::tex2d(device, w, h, DXGI_FORMAT_R8G8B8A8_UNORM, D3D11_USAGE_DEFAULT,
            (D3D11_BIND_UNORDERED_ACCESS.0 | D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32, 0)?;
        let (mut shader, mut input, mut target) = (None, None, None);
        unsafe {
            device.CreateComputeShader(&code, None, Some(&mut shader)).map_err(|e| e.to_string())?;
            device.CreateShaderResourceView(desktop, None, Some(&mut input)).map_err(|e| e.to_string())?;
            device.CreateUnorderedAccessView(&output, None, Some(&mut target)).map_err(|e| e.to_string())?;
        }
        tracing::info!("HDR scRGB to SDR BT.709, reference white {:.1} nits", white as f32 * 0.08);
        Ok(Self {
            output, shader: shader.ok_or("Missing HDR shader")?, input: input.ok_or("Missing HDR input")?,
            target: target.ok_or("Missing SDR target")?, groups: (w.div_ceil(16), h.div_ceil(16)),
        })
    }

    pub fn apply(&self, ctx: &ID3D11DeviceContext) {
        unsafe {
            ctx.CSSetShader(&self.shader, None);
            ctx.CSSetShaderResources(0, Some(&[Some(self.input.clone())]));
            ctx.CSSetUnorderedAccessViews(0, 1, Some(&Some(self.target.clone())), None);
            ctx.Dispatch(self.groups.0, self.groups.1, 1);
            // Release the output binding before the video processor reads it.
            ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
            ctx.CSSetShaderResources(0, Some(&[None]));
        }
    }
}

#[test]
fn shader_compiles_for_windows_sdr_white_levels() {
    for white in [1000, 2500, 5000] {
        assert!(compile(white).unwrap().starts_with(b"DXBC"));
    }
}

#[test]
fn warp_preserves_highlights_and_normalizes_windows_white() {
    use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0};
    use windows::Win32::Foundation::HMODULE;
    use crate::gpuscale::tex2d;
    let mut device = None;
    let mut ctx = None;
    unsafe {
        D3D11CreateDevice(None, D3D_DRIVER_TYPE_WARP, HMODULE::default(), D3D11_CREATE_DEVICE_FLAG(0),
            Some(&[D3D_FEATURE_LEVEL_11_0]), D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut ctx)).unwrap();
        let device = device.unwrap();
        let ctx = ctx.unwrap();
        let input = tex2d(&device, 5, 1, DXGI_FORMAT_R16G16B16A16_FLOAT, D3D11_USAGE_DEFAULT,
            D3D11_BIND_SHADER_RESOURCE.0 as u32, 0).unwrap();
        let readback = tex2d(&device, 5, 1, DXGI_FORMAT_R8G8B8A8_UNORM, D3D11_USAGE_STAGING,
            0, D3D11_CPU_ACCESS_READ.0 as u32).unwrap();
        // Linear scRGB values 0, 0.25, 1, 2.5 and 12.5 (1000 nits).
        let pixels = [0u16, 0x3400, 0x3c00, 0x4100, 0x4a40].map(|v| [v, v, v, 0x3c00]);
        ctx.UpdateSubresource(&input, 0, None, pixels.as_ptr().cast(), 40, 0);
        let render = |white| {
            let mapper = ToneMap::new(&device, &input, 5, 1, white).unwrap();
            mapper.apply(&ctx);
            ctx.CopyResource(&readback, &mapper.output);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&readback, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).unwrap();
            let values = std::array::from_fn::<_, 5, _>(|i| *mapped.pData.cast::<u8>().add(i * 4));
            ctx.Unmap(&readback, 0);
            values
        };
        let a = render(1000);
        let b = render(2500);
        assert_eq!(a[0], 0);
        assert!((124..=126).contains(&a[1]), "BT.709 midtone: {a:?}");
        assert!(a.windows(2).all(|pair| pair[0] < pair[1]), "{a:?}");
        assert_eq!(a[2], b[3]);
        assert!(b[2] < a[2]);
    }
}
