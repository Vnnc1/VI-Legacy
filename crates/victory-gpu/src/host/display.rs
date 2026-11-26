//! Composites the SDR scene and premultiplied UI planes submitted to PresentX.

use super::*;
use std::sync::Arc;
use windows::core::{Result, s};

pub(crate) struct Surface {
    pub(crate) image: Arc<crate::resource::HostTexture>,
    pub(crate) source: Option<[i32; 4]>,
    pub(crate) placement: [f32; 4],
}

/// Optional spatial presentation of the game's linear HDR render target.
/// Select the producer by shader identity, since resources rotate and alias.
pub(crate) fn spatial_source() -> Option<&'static [String]> {
    static SOURCE: std::sync::OnceLock<Option<Vec<String>>> = std::sync::OnceLock::new();
    SOURCE.get_or_init(|| {
        let setting = std::env::var("VICTORY_SPATIAL_SCENE_PS").ok()?;
        let sources: Vec<_> = setting.split(',').map(str::trim)
            .filter(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .map(str::to_ascii_lowercase).collect();
        (!sources.is_empty()).then_some(sources)
    }).as_deref()
}

pub(super) type SceneFrame = (u64, Arc<crate::resource::HostTexture>);
static SCENE: std::sync::Mutex<Option<SceneFrame>> = std::sync::Mutex::new(None);

pub(super) fn publish_scene(scene: SceneFrame) {
    let mut latest = SCENE.lock().unwrap_or_else(|e| e.into_inner());
    if latest.as_ref().is_none_or(|(frame, _)| *frame <= scene.0) {
        *latest = Some(scene);
    }
}

fn take_scene(frame: u64) -> Option<Surface> {
    let mut current = SCENE.lock().unwrap_or_else(|e| e.into_inner());
    #[cfg(feature = "diagnostics")]
    if crate::capture::target_frame(frame) {
        tracing::info!(frame, rendered = ?current.as_ref().map(|s| s.0), "spatial scene at presentation");
    }
    if current.as_ref().is_none_or(|(n, _)| *n > frame) {
        return None;
    }
    let (rendered, image) = current.take()?;
    (rendered == frame).then_some(Surface { image, source: None, placement: [0., 0., 1., 1.] })
}

#[cfg(test)]
#[test]
fn compositor_compiles_with_the_runtime_hlsl_compiler() {
    compile(SHADER, s!("main"), s!("cs_5_1")).expect("SDR and spatial HDR composition");
}

/// Scale the output and swap chain only. Plane rectangles remain in their own texel coordinates.
fn composition_size(width: u64, height: u32, cap: Option<u32>) -> (u64, u32) {
    match cap {
        Some(cap) if cap > 0 && cap < height => {
            let scaled = (width * u64::from(cap) + u64::from(height / 2)) / u64::from(height);
            (scaled.max(1), cap)
        }
        _ => (width, height),
    }
}

#[test]
fn output_cap_preserves_aspect_and_never_enlarges_a_plane() {
    assert_eq!(composition_size(1920, 1080, Some(720)), (1280, 720));
    assert_eq!(composition_size(2560, 1080, Some(720)), (1707, 720));
    assert_eq!(composition_size(1280, 720, Some(1080)), (1280, 720));
    assert_eq!(composition_size(1920, 1080, None), (1920, 1080));
}

impl Surface {
    fn coordinates(&self, width: u64, height: u32) -> [[f32; 4]; 2] {
        let [l, t, r, b] = self.source.unwrap_or([0, 0, width as i32, height as i32]);
        let (w, h) = (width as f32, height as f32);
        [
            [l as f32 / w, t as f32 / h, r as f32 / w, b as f32 / h],
            self.placement,
        ]
    }
}

const SHADER: &str = r#"
Texture2D<float4> scene : register(t0);
Texture2D<float4> ui : register(t1);
RWTexture2D<float4> screen : register(u0);
SamplerState linearClamp : register(s0);
cbuffer Layout : register(b0) { float4 src0, dst0, src1, dst1; uint linearScene; }
float4 plane(Texture2D<float4> image, float2 uv, float4 src, float4 dst) {
    if (any(uv < dst.xy) || any(uv >= dst.zw)) return 0;
    return image.SampleLevel(linearClamp, lerp(src.xy, src.zw, (uv-dst.xy)/(dst.zw-dst.xy)), 0);
}
[RootSignature("DescriptorTable(SRV(t0,numDescriptors=2),UAV(u0)),RootConstants(num32BitConstants=17,b0),StaticSampler(s0,filter=FILTER_MIN_MAG_MIP_LINEAR,addressU=TEXTURE_ADDRESS_CLAMP,addressV=TEXTURE_ADDRESS_CLAMP,addressW=TEXTURE_ADDRESS_CLAMP)")]
[numthreads(8,8,1)]
void main(uint3 id : SV_DispatchThreadID) {
    uint w,h; screen.GetDimensions(w,h);
    if (id.x>=w || id.y>=h) return;
    float2 uv = (float2(id.xy)+0.5)/float2(w,h);
    float4 base = plane(scene, uv, src0, dst0);
    if (linearScene) {
        float3 radiance = max(base.rgb, 0);
        float3 mapped = radiance / (1 + radiance);
        base.rgb = max(1.055 * pow(mapped, 1.0/2.4) - 0.055, 0);
        base.rgb = lerp(12.92 * mapped, base.rgb, step(0.0031308, mapped));
    }
    float4 over = plane(ui, uv, src1, dst1);
    screen[id.xy] = float4(over.rgb + base.rgb * (1-over.a), 1);
}
"#;

pub(super) struct Compositor {
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
    views: ID3D12DescriptorHeap,
    output: ID3D12Resource,
    list: HostList,
    size: (u64, u32),
}

impl Compositor {
    fn new(host: &Host, size: (u64, u32)) -> Result<Self> {
        let code = compile(SHADER, s!("main"), s!("cs_5_1"))?;
        let device = &host.device;
        // SAFETY: descriptions refer to live data through each creation.
        unsafe {
            let root: ID3D12RootSignature = device.CreateRootSignature(0, &code)?;
            let pipeline =
                device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE {
                        pShaderBytecode: code.as_ptr().cast(),
                        BytecodeLength: code.len(),
                    },
                    ..Default::default()
                })?;
            let views = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                NumDescriptors: 3,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })?;
            let mut output = None;
            device.CreateCommittedResource(
                &D3D12_HEAP_PROPERTIES {
                    Type: D3D12_HEAP_TYPE_DEFAULT,
                    CreationNodeMask: 1,
                    VisibleNodeMask: 1,
                    ..Default::default()
                },
                D3D12_HEAP_FLAG_NONE,
                &D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                    Width: size.0,
                    Height: size.1,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                    ..Default::default()
                },
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut output,
            )?;
            let list = host.new_list()?;
            list.close();
            Ok(Self {
                root,
                pipeline,
                views,
                output: output.unwrap(),
                list,
                size,
            })
        }
    }

    fn compose(&self, host: &Host, planes: [&Surface; 2], linear_scene: bool) {
        // SAFETY: execute waits for the previous use of the descriptors and command list.
        unsafe {
            self.list.reset();
            let list = &self.list.list;
            let mut slot = self.views.GetCPUDescriptorHandleForHeapStart();
            let stride = host
                .device
                .GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV)
                as usize;
            let mut constants = [[[0.; 4]; 2]; 2];
            let mut restore = Vec::with_capacity(3);
            for (i, plane) in planes.into_iter().enumerate() {
                let tex = &plane.image.texture;
                let desc = tex.GetDesc();
                constants[i] = plane.coordinates(desc.Width, desc.Height);
                let view = D3D12_SHADER_RESOURCE_VIEW_DESC {
                    Format: if linear_scene && i == 0 { DXGI_FORMAT_R16G16B16A16_FLOAT } else { DXGI_FORMAT_R8G8B8A8_UNORM },
                    ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
                    Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                    Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                        Texture2D: D3D12_TEX2D_SRV {
                            MipLevels: 1,
                            ..Default::default()
                        },
                    },
                };
                host.device.CreateShaderResourceView(tex, Some(&view), slot);
                slot.ptr += stride;
                let before =
                    D3D12_RESOURCE_STATES(plane.image.state.load(Ordering::Relaxed) as i32);
                let read = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
                if !before.contains(read) && (i == 0 || tex != &planes[0].image.texture) {
                    list.ResourceBarrier(&[transition(tex, before, read)]);
                    restore.push(transition(tex, read, before));
                }
            }
            host.device
                .CreateUnorderedAccessView(&self.output, None, None, slot);
            let common = D3D12_RESOURCE_STATE_COMMON;
            let uav = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
            list.ResourceBarrier(&[transition(&self.output, common, uav)]);
            list.SetDescriptorHeaps(&[Some(self.views.clone())]);
            list.SetComputeRootSignature(&self.root);
            list.SetPipelineState(&self.pipeline);
            list.SetComputeRootDescriptorTable(0, self.views.GetGPUDescriptorHandleForHeapStart());
            list.SetComputeRoot32BitConstants(1, 16, constants.as_ptr().cast(), 0);
            list.SetComputeRoot32BitConstant(1, u32::from(linear_scene), 16);
            list.Dispatch((self.size.0 as u32).div_ceil(8), self.size.1.div_ceil(8), 1);
            restore.push(transition(&self.output, uav, common));
            list.ResourceBarrier(&restore);
            self.list.close();
            host.execute(&[&self.list]);
        }
    }
}

impl Host {
    pub(crate) fn present_pair(
        &self,
        base: &Surface,
        overlay: &Surface,
        frame: u64,
    ) -> Result<Option<bool>> {
        // SAFETY: both input resources are held for the duration of composition.
        let [a, b] = unsafe {
            [
                base.image.texture.GetDesc(),
                overlay.image.texture.GetDesc(),
            ]
        };
        if [a, b].iter().any(|d| {
            !matches!(d.Format.0, 27 | 28)
                || d.SampleDesc.Count != 1
                || d.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D
                || d.DepthOrArraySize != 1
                || d.Flags.contains(D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE)
        }) {
            return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
                crate::object::E_NOTIMPL,
            )));
        }
        static CAP: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
        let cap = CAP.get_or_init(|| std::env::var("VICTORY_COMPOSE_HEIGHT").ok()?.trim().parse().ok());
        let size = composition_size(a.Width, a.Height, *cap);
        let mut state = self.compositor.lock().unwrap_or_else(|e| e.into_inner());
        if state.as_ref().is_none_or(|c| c.size != size) {
            settle_now(WHY_SYNC);
            *state = Some(Compositor::new(self, size)?);
        }
        let compositor = state.as_ref().unwrap();
        let spatial = spatial_source().and_then(|_| take_scene(frame));
        if let Some(scene) = &spatial {
            static FIRST: std::sync::Once = std::sync::Once::new();
            FIRST.call_once(|| {
                // SAFETY: the chosen scene owns its resource.
                let source = unsafe { scene.image.texture.GetDesc() };
                tracing::info!(frame, source_width = source.Width, source_height = source.Height,
                    output_width = size.0, output_height = size.1,
                    primary_width = a.Width, primary_height = a.Height,
                    ui_width = b.Width, ui_height = b.Height,
                    "presenting the rendered HDR scene with spatial scaling");
            });
        }
        compositor.compose(self, [spatial.as_ref().unwrap_or(base), overlay], spatial.is_some());
        Ok(self.present(
            &compositor.output,
            D3D12_RESOURCE_STATE_COMMON.0 as u32,
            frame,
        ))
    }
}
