//! Fail closed for video. CI explicitly opts into software for Xvfb regression tests.
pub fn strict() -> bool {
    static STRICT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *STRICT.get_or_init(|| !(std::env::var("KPLAYER_TEST_SOFTWARE").as_deref()==Ok("1")
        && std::env::var("LIBGL_ALWAYS_SOFTWARE").as_deref()==Ok("1")))
}
pub fn usable_renderer(renderer:&str)->bool {
    let name=renderer.trim().to_ascii_lowercase();
    !name.is_empty() && !["llvmpipe","softpipe","swrast","swiftshader","software rasterizer","lavapipe","gdi generic","microsoft basic render","swr (","software renderer"].iter().any(|s|name.contains(*s))
}
pub fn hardware(active:&str)->bool {
    matches!(active.trim_end_matches("-copy"),"vaapi"|"nvdec"|"cuda"|"vdpau"|"vulkan"|"drm"|"rkmpp"|"d3d11va"|"dxva2"|"videotoolbox"|"mediacodec"|"v4l2m2m")
}
pub fn method(requested:&str)->&str {
    match requested {
        "auto"|"auto-safe"|"auto-copy"|"vaapi"|"vaapi-copy"|"nvdec"|"nvdec-copy"|"vdpau"|"vdpau-copy"=>requested,
        _=>"auto",
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn reject_cpu_renderers(){
        for s in ["","llvmpipe (LLVM 20)","softpipe","Google SwiftShader","Software Rasterizer"]{assert!(!usable_renderer(s));}
        assert!(usable_renderer("AMD Radeon RX 580 Series (radeonsi)"));
    }
    #[test] fn require_real_decoder(){
        for s in ["","no","none","auto","false","unknown"]{assert!(!hardware(s));}
        for s in ["vaapi","vaapi-copy","nvdec"]{assert!(hardware(s));}
        assert_eq!(method("no"),"auto");
        assert_eq!(method("vaapi-copy"),"vaapi-copy");
    }
}
