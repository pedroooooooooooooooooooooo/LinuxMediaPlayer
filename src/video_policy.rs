//! Efficient embedded playback. The decoded video keeps its original resolution;
//! bilinear sampling is only the unavoidable fit to the drawable window.
//! Film mode uses a static HDR-to-SDR curve rather than per-frame peak analysis.

const COMMON: &[(&str, &str)] = &[
    ("video-sync", "audio"),
    ("framedrop", "vo"),
    ("vd-lavc-threads", "0"),
    ("interpolation", "no"),
    ("deinterlace", "no"),
    ("deband", "no"),
    ("scale", "bilinear"),
    ("cscale", "bilinear"),
    ("dscale", "bilinear"),
    ("correct-downscaling", "no"),
    ("sigmoid-upscaling", "no"),
    ("linear-downscaling", "no"),
    ("linear-upscaling", "no"),
    ("dither-temporal", "no"),
    ("icc-profile-auto", "no"),
    ("hdr-compute-peak", "no"),
    ("target-peak", "auto"),
];

const FILM: &[(&str, &str)] = &[
    ("target-prim", "bt.709"),
    ("target-trc", "bt.1886"),
    ("tone-mapping", "mobius"),
];

const STANDARD: &[(&str, &str)] = &[
    ("target-prim", "auto"),
    ("target-trc", "auto"),
    ("tone-mapping", "auto"),
];

pub fn options(film: bool) -> impl Iterator<Item = (&'static str, &'static str)> {
    COMMON.iter().copied().chain(color_options(film))
}

pub fn color_options(film: bool) -> impl Iterator<Item = (&'static str, &'static str)> {
    (if film { FILM } else { STANDARD }).iter().copied()
}

pub fn manages(key: &str) -> bool {
    COMMON.iter().chain(FILM.iter()).any(|(name, _)| *name == key)
        || matches!(key, "glsl-shaders" | "vf" | "profile" | "icc-profile" | "gamut-warning" | "tone-mapping-param")
}

pub fn is_hdr(transfer: &str) -> bool {
    matches!(transfer.to_ascii_lowercase().as_str(),
        "pq" | "hlg" | "smpte2084" | "smpte-st2084" | "arib-std-b67")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    #[test]
    fn both_modes_keep_only_cheap_sampling_and_no_extra_filters() {
        for film in [true, false] {
            let options: BTreeMap<_,_> = options(film).collect();
            for key in ["scale", "cscale", "dscale"] { assert_eq!(options[key], "bilinear"); }
            for key in ["interpolation", "deband", "deinterlace", "hdr-compute-peak", "correct-downscaling", "sigmoid-upscaling", "linear-downscaling", "linear-upscaling"] {
                assert_eq!(options[key], "no");
            }
            assert_eq!(options["framedrop"], "vo");
            assert_eq!(options["vd-lavc-threads"], "0");
            assert!(!options.contains_key("vf"));
            assert!(!options.contains_key("glsl-shaders"));
        }
    }
    #[test]
    fn film_uses_static_sdr_mapping_and_standard_uses_auto_output() {
        let film: BTreeMap<_,_> = color_options(true).collect();
        let std: BTreeMap<_,_> = color_options(false).collect();
        assert_eq!(film["tone-mapping"], "mobius");
        assert_eq!(film["target-prim"], "bt.709");
        assert_eq!(film["target-trc"], "bt.1886");
        assert_eq!(std["target-trc"], "auto");
        assert!(is_hdr("pq") && is_hdr("hlg"));
        assert!(!is_hdr("bt.1886"));
        assert!(manages("scale") && manages("tone-mapping") && manages("vf"));
        assert!(!manages("hwdec") && !manages("sub-font-size"));
    }
}
