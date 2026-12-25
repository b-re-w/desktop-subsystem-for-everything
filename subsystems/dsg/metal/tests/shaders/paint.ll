; Written by hand, not by a Metal compiler. In Metal's shading language it is:
;
;   fragment float4 paint(Corner in [[stage_in]], texture2d<float> image [[texture(0)]],
;                         sampler nearest [[sampler(0)]], constant float4& tint [[buffer(0)]]) {
;       return image.sample(nearest, in.uv) * tint;
;   }
source_filename = "paint"
target datalayout = "e-p:64:64:64-i1:8:8-i8:8:8-i16:16:16-i32:32:32-i64:64:64-f32:32:32-f64:64:64-v16:16:16-v24:32:32-v32:32:32-v48:64:64-v64:64:64-v96:128:128-v128:128:128-v192:256:256-v256:256:256-v512:512:512-v1024:1024:1024-n8:16:32"
target triple = "air64-apple-macosx14.0.0"

define <4 x float> @paint(<2 x float> %uv, ptr addrspace(1) nocapture readonly %image, ptr addrspace(2) nocapture readonly %nearest, ptr addrspace(2) nocapture readonly dereferenceable(16) %tint) {
entry:
  %sample = tail call { <4 x float>, i8 } @air.sample_texture_2d.v4f32(ptr addrspace(1) nocapture readonly %image, ptr addrspace(2) nocapture readonly %nearest, <2 x float> %uv, i1 true, <2 x i32> zeroinitializer, i1 false, float 0.0, float 0.0, i32 0)
  %texel = extractvalue { <4 x float>, i8 } %sample, 0
  %by = load <4 x float>, ptr addrspace(2) %tint, align 16
  %color = fmul <4 x float> %texel, %by
  ret <4 x float> %color
}

declare { <4 x float>, i8 } @air.sample_texture_2d.v4f32(ptr addrspace(1) nocapture readonly, ptr addrspace(2) nocapture readonly, <2 x float>, i1, <2 x i32>, i1, float, float, i32)

!air.fragment = !{!0}
!0 = !{ptr @paint, !1, !3}
!1 = !{!2}
!2 = !{!"air.render_target", i32 0, i32 0, !"air.arg_type_name", !"float4"}
!3 = !{!4, !5, !6, !7}
!4 = !{i32 0, !"air.fragment_input", !"generated(2uvDv2_f)", !"air.center", !"air.perspective", !"air.arg_type_name", !"float2", !"air.arg_name", !"uv"}
!5 = !{i32 1, !"air.texture", !"air.location_index", i32 0, i32 1, !"air.sample", !"air.arg_type_name", !"texture2d<float, sample>", !"air.arg_name", !"image"}
!6 = !{i32 2, !"air.sampler", !"air.location_index", i32 0, i32 1, !"air.arg_type_name", !"sampler", !"air.arg_name", !"nearest"}
!7 = !{i32 3, !"air.buffer", !"air.buffer_size", i32 16, !"air.location_index", i32 0, i32 1, !"air.read", !"air.address_space", i32 2, !"air.arg_type_size", i32 16, !"air.arg_type_align_size", i32 16, !"air.arg_type_name", !"float4", !"air.arg_name", !"tint"}

!air.version = !{!100}
!air.language_version = !{!101}
!100 = !{i32 2, i32 6, i32 0}
!101 = !{!"Metal", i32 3, i32 1, i32 0}
