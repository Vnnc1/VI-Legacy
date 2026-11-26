//! Composites the SDR scene and premultiplied UI planes submitted to PresentX.

use super::*;
use std::sync::Arc;
use windows::core::{Result, s};

pub(crate) struct Surface {
    pub(crate) image: Arc<crate::resource::HostTexture>,
    pub(crate) source: Option<[i32; 4]>,
    pub(crate) placement: [f32; 4],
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
cbuffer Layout : register(b0) { float4 src0, dst0, src1, dst1; }
float4 plane(Texture2D<float4> image, float2 uv, float4 src, float4 dst) {
    if (any(uv < dst.xy) || any(uv >= dst.zw)) return 0;
    return image.SampleLevel(linearClamp, lerp(src.xy, src.zw, (uv-dst.xy)/(dst.zw-dst.xy)), 0);
}
[RootSignature("DescriptorTable(SRV(t0,numDescriptors=2),UAV(u0)),RootConstants(num32BitConstants=16,b0),StaticSampler(s0,filter=FILTER_MIN_MAG_MIP_LINEAR,addressU=TEXTURE_ADDRESS_CLAMP,addressV=TEXTURE_ADDRESS_CLAMP,addressW=TEXTURE_ADDRESS_CLAMP)")]
[numthreads(8,8,1)]
void main(uint3 id : SV_DispatchThreadID) {
    uint w,h; screen.GetDimensions(w,h);
    if (id.x>=w || id.y>=h) return;
    float2 uv = (float2(id.xy)+0.5)/float2(w,h);
    float4 base = plane(scene, uv, src0, dst0);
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

    fn compose(&self, host: &Host, planes: [&Surface; 2]) {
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
                    Format: DXGI_FORMAT_R8G8B8A8_UNORM,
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
        let size = (a.Width, a.Height);
        let mut state = self.compositor.lock().unwrap_or_else(|e| e.into_inner());
        if state.as_ref().is_none_or(|c| c.size != size) {
            settle_now(WHY_SYNC);
            *state = Some(Compositor::new(self, size)?);
        }
        let compositor = state.as_ref().unwrap();
        compositor.compose(self, [base, overlay]);
        Ok(self.present(
            &compositor.output,
            D3D12_RESOURCE_STATE_COMMON.0 as u32,
            frame,
        ))
    }
}
