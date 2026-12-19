# Vulkan and size optimization

## Renderer topology

Stable: egui/Glow -> mpv render API (OpenGL FBO). Experimental: egui/wgpu Vulkan -> separate native mpv gpu-next Vulkan window. On X11 or Windows a supported VO may accept a child window ID (wid); Wayland has no equivalent portable numeric handle. Do not pass a Wayland surface pointer as wid. Do not infer GPU Video decode from the graphics API. Report current-vo and hwdec-current independently.

The Vulkan branch probes hardware adapters and falls back to the stable embedded renderer before GUI startup if the adapter or libmpv initialization fails. Live switching requires a controlled renderer/player recreation with playlist/index, position, pause state, tracks, speed and audio restored; this is not yet implemented. A later swapchain/device failure is not fully covered.

## Native mpv settings (verify with installed mpv --list-options)

```ini
vo=gpu-next,gpu
gpu-api=vulkan,opengl
gpu-context=auto
hwdec=auto-safe
vulkan-async-transfer=yes
vulkan-async-compute=yes
vulkan-queue-count=1
swapchain-depth=2
gpu-sw=no
```

Ordered GPU API syntax requires a compatible mpv version. Older builds use a single API. X11: x11vk; Wayland: waylandvk; Windows: winvk. D3D11VA direct interop is for D3D11/ANGLE, not guaranteed on Vulkan. Vulkan Video requires codec/device extensions; VAAPI/NVDEC may be used with interop or copy fallback. Keep SDR film policy static and light; dynamic HDR and FSR must be optional. FSR only below 1080p when output is larger, off for >=1080p, never active in Film mode. Check actual shader compatibility and avoid automatically upscaling 4K.

## Measured baseline (previous 96.6 MB Cinema AppImage)

234 MiB decompressed; executable ~11 MiB, libraries ~224 MiB. Biggest: ICU data 30 MiB, Codec2 17, x265 16, libavcodec 16, libavfilter 13, libplacebo 8.5, LAPACK 7, SVT-AV1 encoder 6.9. These are uncompressed sizes, not additive compressed savings. Do not delete transitive NEEDED libraries.

1. Prefer Flatpak/native package shared runtimes; compare fresh install including runtimes, not only bundle.
2. Rebuild FFmpeg minimal-external configuration, keep decoders/demuxers/parsers/protocols, hardware APIs, libass, libplacebo, avfilter and required audio filters. Remove external encoder-only dependencies via configure, not by deleting .so files. Preserve screenshot PNG/MJPEG/WebP encoders and related image muxers; keep SPDIF muxer for passthrough. Thumbnail CLI is optional and should be independently tested. Test all formats before claiming parity.
3. Existing AppImage excludes host GL/EGL/Vulkan/Wayland/X11/DRM and glibc. Avoid bundling Mesa/ICDs. Build against older supported glibc baseline. Audit recursively with readelf -d and ldd.
4. Compare cargo build --release vs cargo build --profile compact. Use a separate symbol build for cargo-bloat or nm. Do not change hot-path optimization without benchmarks.
5. Avoid UPX for the release: AppImage already compresses the filesystem; extra compression can slow cold start and complicate crash diagnostics.

Upstream: https://mpv.io/manual/master/ ; https://github.com/mpv-player/mpv/issues/11739 ; https://github.com/mpv-player/mpv/blob/master/include/mpv/render.h ; https://ffmpeg.org/ffmpeg-all.html
