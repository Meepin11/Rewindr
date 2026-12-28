//! Builds the FFmpeg command line for the continuous capture -> segmented buffer pipeline.
//! Kept free of I/O so it can be unit-tested.

use std::path::PathBuf;

pub const SEGMENT_SECONDS: u32 = 1;

/// Every stream is stamped with the real wall clock (microseconds since 1970) so that audio and video
/// line up by construction and the segment list directly tells us when each segment happened.
const VIDEO_WALLCLOCK: &str = ",setpts=PTS+RTCSTART/(TB*1000000)";

/// Audio reaches FFmpeg this much later than it was captured (jitter allowance + WASAPI/engine buffering).
/// Measured on real hardware with a flash+beep rig (median audio-minus-video was +108 ms without compensation; re-tuned after splitting the audio/video filter graphs).
/// Subtracted from the audio timestamps; `audio_delay_ms` in the config is the user's fine-tune.
const AUDIO_PIPELINE_LATENCY_MS: i32 = 165;

#[derive(Debug, Clone, PartialEq)]
pub struct AudioInput {
    /// Windows named pipe path, e.g. `\\.\pipe\rewind-sys-1234-0`.
    pub pipe: String,
    pub sample_rate: u32,
    pub channels: u32,
    pub label: String,
}

/// Video delivered as raw NV12 frames through a pipe (the GPU resizer) instead of FFmpeg's own screen grabber.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuVideoInput {
    pub tone_mapped: bool,
    pub pipe: String,
    pub width: u32,
    pub height: u32,
    /// Wall-clock time (microseconds since 1970) at which frame 0 was scheduled; frame n is stamped start + n/fps.
    pub start_epoch_us: i64,
    /// Added to the timestamps. The picture in frame n is about one pipeline step older than its slot, so
    /// this nudges it later to keep it in step with audio.
    pub stamp_shift_ms: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PipelineCfg {
    pub adapter_index: u32,
    pub output_index: u32,
    pub native_w: u32,
    pub native_h: u32,
    pub out_w: u32,
    pub out_h: u32,
    pub fps: u32,
    /// "nvenc" | "amf" | "qsv" | "cpu"
    pub encoder: String,
    /// "h264" | "hevc"
    pub codec: String,
    pub bitrate_kbps: u32,
    pub capture_cursor: bool,
    pub audio: Vec<AudioInput>,
    /// When set, frames come from the GPU resizer instead of `ddagrab`.
    pub gpu_video: Option<GpuVideoInput>,
    /// Fine-tune: positive delays audio relative to video. 0 is right for most PCs.
    pub audio_delay_ms: i32,
    /// Directory holding the rolling segments.
    pub seg_dir: PathBuf,
    /// Distinguishes files of different pipeline runs.
    pub epoch: u32,
}

impl PipelineCfg {
    pub fn capture_backend(&self) -> &'static str {
        match &self.gpu_video {
            Some(g) if g.tone_mapped => "DXGI scRGB → SDR BT.709",
            Some(_) => "DXGI/D3D11 NV12",
            None => "FFmpeg ddagrab",
        }
    }

    pub fn needs_scaling(&self) -> bool {
        self.out_w != self.native_w || self.out_h != self.native_h
    }
    pub fn list_path(&self) -> PathBuf {
        self.seg_dir.join(format!("list_{}.csv", self.epoch))
    }
    pub fn segment_pattern(&self) -> PathBuf {
        self.seg_dir.join(format!("seg_{}_%06d.ts", self.epoch))
    }
}

fn video_filter(c: &PipelineCfg, amf_download: bool) -> String {
    let mut f = format!(
        "ddagrab=output_idx={}:framerate={}:draw_mouse={}",
        c.output_index,
        c.fps,
        if c.capture_cursor { 1 } else { 0 }
    );
    let download = c.encoder == "cpu" || (c.encoder == "amf" && amf_download);
    if c.needs_scaling() {
        // No vendor-neutral zero-copy scaler exists in FFmpeg, so scaled capture goes through
        // system memory (costs CPU - the UI warns about this).
        f.push_str(&format!(
            ",hwdownload,format=bgra,scale={}:{}:flags=bilinear:in_range=full:out_range=tv:out_color_matrix=bt709,format=nv12",
            c.out_w, c.out_h
        ));
    } else if download {
        f.push_str(",hwdownload,format=bgra,scale=in_range=full:out_range=tv:out_color_matrix=bt709,format=nv12");
    } else if c.encoder == "qsv" {
        f.push_str(",hwmap=derive_device=qsv,format=qsv");
    }
    f
}

pub(crate) const SDR_TAGS: [&str; 8] = ["-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv"];

/// Some encoders derive VUI from input frames even when output color flags are supplied.
/// Set the bitstream metadata as well, so MPEG-TS and stream-copy exports agree.
pub(crate) fn sdr_metadata(codec: &str) -> String {
    format!("{codec}_metadata=colour_primaries=1:transfer_characteristics=1:matrix_coefficients=1:video_full_range_flag=0")
}

pub(crate) fn video_codec_args(encoder: &str, codec: &str, fps: u32, bitrate_kbps: u32) -> Vec<String> {
    let b = bitrate_kbps;
    let g = fps.to_string();
    let hevc = codec == "hevc";
    let mut a: Vec<String> = Vec::new();
    let mut push = |xs: &[&str]| a.extend(xs.iter().map(|s| s.to_string()));
    match (encoder, hevc) {
        ("nvenc", h) => {
            push(&["-c:v", if h { "hevc_nvenc" } else { "h264_nvenc" }]);
            push(&["-preset", "p4", "-tune", "hq", "-rc", "cbr", "-bf", "0", "-forced-idr", "1"]);
            push(&["-spatial-aq", "1"]);
        }
        ("amf", h) => {
            push(&["-c:v", if h { "hevc_amf" } else { "h264_amf" }]);
            push(&["-usage", "transcoding", "-quality", "balanced", "-rc", "cbr", "-bf", "0"]);
        }
        ("qsv", h) => {
            push(&["-c:v", if h { "hevc_qsv" } else { "h264_qsv" }]);
            push(&["-preset", "medium", "-look_ahead", "0", "-bf", "0"]);
        }
        (_, h) => {
            push(&["-c:v", if h { "libx265" } else { "libx264" }]);
            if h {
                push(&["-preset", "veryfast", "-x265-params", "log-level=error:bframes=0"]);
            } else {
                push(&["-preset", "veryfast", "-bf", "0", "-sc_threshold", "0"]);
            }
        }
    }
    push(&["-b:v", &format!("{b}k"), "-maxrate", &format!("{}k", b + b / 4), "-bufsize", &format!("{}k", b * 2)]);
    push(&["-g", &g, "-keyint_min", &g]);
    // One IDR per second comes from -g; (-force_key_frames would misfire on wall-clock timestamps.)
    if hevc {
        push(&["-tag:v", "hvc1"]);
    }
    // Tag the stream so players use the correct HD colour matrix.
    push(&SDR_TAGS);
    push(&["-bsf:v", &sdr_metadata(codec)]);
    a
}

/// Full FFmpeg argument list (without the program name).
pub fn build_args(c: &PipelineCfg) -> Vec<String> {
    build_capture_args(c, false)
}

pub(crate) fn build_capture_args(c: &PipelineCfg, amf_download: bool) -> Vec<String> {
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "warning", "-nostats", "-y", "-copyts"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    // ddagrab otherwise uses FFmpeg's default GPU. On a PC with two GPUs (laptop iGPU + dGPU) a monitor wired to the
    // other one captures black, so name the adapter the monitor is actually on.
    if c.gpu_video.is_none() {
        a.extend(["-init_hw_device".to_string(), format!("d3d11va=dda:{}", c.adapter_index), "-filter_hw_device".into(), "dda".into()]);
    }

    // Video and audio get SEPARATE filter graphs. In one shared graph FFmpeg advances both inputs in timestamp lockstep,
    // so the audio's real-time arrival throttles the video and a video source that starts late can never catch up.
    // Volume/mute are applied live inside the audio feeders, not here.
    let video_graph = match &c.gpu_video {
        Some(g) => format!(
            // Frames carry their position in the stream; this puts them on the wall clock. `setparams` labels the raw frames
            // BT.709 limited-range (what the GPU resizer produces); without it FFmpeg silently inserts a CPU colour conversion
            // to satisfy the encoder's colour flags (~1.5 cores).
            "[{}:v]setpts=PTS+({}/(TB*1000000))+({}/1000)/TB,setparams=range=tv:colorspace=bt709:color_primaries=bt709:color_trc=bt709[v]",
            c.audio.len(),
            g.start_epoch_us,
            g.stamp_shift_ms
        ),
        None => format!("{}{}[v]", video_filter(c, amf_download), VIDEO_WALLCLOCK),
    };
    let shift_ms = c.audio_delay_ms - AUDIO_PIPELINE_LATENCY_MS;
    let audio_ts = format!("asetpts=PTS+({shift_ms}/1000)/TB");
    // (label, filter-output) for every audio track in the file; first one is the default track.
    let mut tracks: Vec<(String, String)> = Vec::new();
    let mut audio_graph = String::new();
    match c.audio.len() {
        0 => {}
        1 => {
            audio_graph.push_str(&format!("[0:a]{audio_ts}[a0]"));
            tracks.push((c.audio[0].label.clone(), "[a0]".into()));
        }
        _ => {
            // Track 1: everything mixed together (what players play by default).
            // Tracks 2..: each source on its own, so they can be edited separately.
            audio_graph.push_str(&format!("[0:a]{audio_ts},asplit=2[s1][s2];[1:a]{audio_ts},asplit=2[m1][m2]"));
            audio_graph.push_str(";[s1][m1]amix=inputs=2:normalize=0:duration=longest,alimiter=limit=0.97[mix]");
            tracks.push(("Mix".into(), "[mix]".into()));
            tracks.push((c.audio[0].label.clone(), "[s2]".into()));
            tracks.push((c.audio[1].label.clone(), "[m2]".into()));
        }
    }
    // Audio inputs come first so input indices are simple (0..n); video is a filter source.
    for au in &c.audio {
        a.extend(
            [
                "-thread_queue_size", "2048", "-use_wallclock_as_timestamps", "1", "-f", "f32le", "-ar", &au.sample_rate.to_string(),
                "-ac", &au.channels.to_string(), "-i", &au.pipe,
            ]
            .iter()
            .map(|s| s.to_string()),
        );
    }
    if let Some(g) = &c.gpu_video {
        a.extend(
            [
                "-thread_queue_size", "16", "-f", "rawvideo", "-pix_fmt", "nv12", "-video_size",
                &format!("{}x{}", g.width, g.height), "-framerate", &c.fps.to_string(), "-i", &g.pipe,
            ]
            .iter()
            .map(|s| s.to_string()),
        );
    }
    a.push("-filter_complex".into());
    a.push(video_graph);
    if !audio_graph.is_empty() {
        a.push("-filter_complex".into());
        a.push(audio_graph);
    }
    a.extend(["-map", "[v]"].iter().map(|s| s.to_string()));
    for (_, out) in &tracks {
        a.push("-map".into());
        a.push(out.clone());
    }
    a.extend(video_codec_args(&c.encoder, &c.codec, c.fps, c.bitrate_kbps));
    if !tracks.is_empty() {
        a.extend(["-c:a", "aac", "-b:a", "160k", "-ar", "48000", "-ac", "2"].iter().map(|s| s.to_string()));
        for (i, (label, _)) in tracks.iter().enumerate() {
            a.push(format!("-metadata:s:a:{i}"));
            a.push(format!("title={label}"));
        }
    }
    a.extend(
        [
            "-f", "segment", "-segment_time", &SEGMENT_SECONDS.to_string(), "-segment_format", "mpegts",
            "-reset_timestamps", "0", "-segment_list_type", "csv", "-segment_list_flags", "+live",
            "-segment_list",
        ]
        .iter()
        .map(|s| s.to_string()),
    );
    a.push(c.list_path().to_string_lossy().into());
    a.push(c.segment_pattern().to_string_lossy().into());
    a
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn cfg() -> PipelineCfg {
        PipelineCfg {
            adapter_index: 0, output_index: 1, native_w: 2560, native_h: 1440, out_w: 2560, out_h: 1440,
            fps: 60, encoder: "nvenc".into(), codec: "h264".into(), bitrate_kbps: 20_000,
            capture_cursor: true, audio: vec![], gpu_video: None, audio_delay_ms: 0, seg_dir: PathBuf::from("C:\\buf"), epoch: 3,
        }
    }
    fn joined(c: &PipelineCfg) -> String {
        build_args(c).join(" ")
    }

    #[test]
    fn second_gpu_is_selected_explicitly() {
        assert!(joined(&cfg()).contains("-init_hw_device d3d11va=dda:0 -filter_hw_device dda"));
        let mut c = cfg();
        c.adapter_index = 1;
        let s = joined(&c);
        assert!(s.contains("-init_hw_device d3d11va=dda:1 -filter_hw_device dda"), "{s}");
    }

    #[test]
    fn amf_retries_native_capture_with_nv12_without_changing_other_encoders() {
        let mut c = cfg();
        c.encoder = "amf".into();
        for codec in ["h264", "hevc"] {
            c.codec = codec.into();
            let direct = build_args(&c).join(" ");
            let retry = build_capture_args(&c, true).join(" ");
            assert!(!direct.contains("hwdownload"));
            assert!(retry.contains("hwdownload,format=bgra,scale=in_range=full:out_range=tv:out_color_matrix=bt709,format=nv12,setpts="));
            for args in [direct, retry] {
                assert!(args.contains(&format!("-c:v {codec}_amf -usage transcoding -quality balanced -rc cbr")));
            }
        }
        c.encoder = "nvenc".into();
        assert_eq!(build_args(&c), build_capture_args(&c, true));
    }

    #[test]
    fn native_nvenc_is_zero_copy() {
        let s = joined(&cfg());
        assert!(s.contains("ddagrab=output_idx=1:framerate=60:draw_mouse=1,setpts="), "{s}");
        assert!(!s.contains("force_key_frames"));
        assert!(!s.contains("hwdownload"));
        assert!(s.contains("-c:v h264_nvenc"));
        assert!(s.contains("-g 60"));
        assert!(s.contains("-copyts"));
        assert!(s.contains("setpts=PTS+RTCSTART/(TB*1000000)[v]"), "{s}");
        assert!(s.contains("-f segment -segment_time 1"));
        assert!(s.contains("seg_3_%06d.ts"));
        assert!(s.contains("list_3.csv"));
    }

    #[test]
    fn downscale_goes_through_cpu_with_correct_size() {
        let mut c = cfg();
        c.out_w = 1920;
        c.out_h = 1080;
        let s = joined(&c);
        assert!(c.needs_scaling());
        assert!(s.contains("scale=1920:1080"), "{s}");
    }

    #[test]
    fn hevc_gets_hvc1_tag_and_encoder() {
        let mut c = cfg();
        c.codec = "hevc".into();
        let s = joined(&c);
        assert!(s.contains("hevc_nvenc"));
        assert!(s.contains("-tag:v hvc1"));
    }

    #[test]
    fn cpu_encoder_downloads_frames() {
        let mut c = cfg();
        c.encoder = "cpu".into();
        let s = joined(&c);
        assert!(s.contains("libx264"));
        assert!(s.contains("hwdownload"));
    }

    #[test]
    fn two_sources_make_mix_plus_separate_tracks() {
        let mut c = cfg();
        c.audio = vec![
            AudioInput { pipe: r"\.\pipe".into(), sample_rate: 48000, channels: 2, label: "System".into() },
            AudioInput { pipe: r"\.\pipe".into(), sample_rate: 48000, channels: 2, label: "Microphone".into() },
        ];
        let s = joined(&c);
        assert!(s.contains("-map [v] -map [mix] -map [s2] -map [m2]"), "{s}");
        assert!(s.contains("amix=inputs=2:normalize=0"));
        assert_eq!(s.matches("-use_wallclock_as_timestamps 1").count(), 2);
        assert!(s.contains("asetpts=PTS+(-165/1000)/TB"), "{s}");
        assert!(s.contains("title=Mix"));
        assert!(s.contains("-metadata:s:a:1 title=System"));
        assert!(s.contains("-metadata:s:a:2 title=Microphone"));
    }

    #[test]
    fn single_source_has_single_track() {
        let mut c = cfg();
        c.audio = vec![AudioInput { pipe: r"\.\pipe".into(), sample_rate: 48000, channels: 2, label: "System".into() }];
        let s = joined(&c);
        assert!(s.contains("-map [v] -map [a0]"));
        assert!(!s.contains("amix"));
        assert!(!s.contains("-map [a1]"));
    }

    #[test]
    fn no_audio_means_no_audio_args() {
        let s = joined(&cfg());
        assert!(!s.contains("-c:a"));
        assert!(!s.contains("f32le"));
    }

    #[test]
    fn user_audio_delay_adjusts_timestamps() {
        let mut c = cfg();
        c.audio = vec![AudioInput { pipe: "p".into(), sample_rate: 48000, channels: 2, label: "System".into() }];
        c.audio_delay_ms = 30;
        assert!(joined(&c).contains("asetpts=PTS+(-135/1000)/TB"));
    }

    #[test]
    fn gpu_resized_video_comes_from_a_pipe_not_ddagrab() {
        let mut c = cfg();
        c.out_w = 1920;
        c.out_h = 1080;
        c.gpu_video = Some(GpuVideoInput { tone_mapped: false, pipe: r"\\.\pipe\vid".into(), width: 1920, height: 1080, start_epoch_us: 1_700_000_000_000_000, stamp_shift_ms: 17 });
        let s = joined(&c);
        assert!(!s.contains("ddagrab"), "{s}");
        assert_eq!(c.capture_backend(), "DXGI/D3D11 NV12");
        c.gpu_video.as_mut().unwrap().tone_mapped = true;
        assert_eq!(c.capture_backend(), "DXGI scRGB → SDR BT.709");
        assert_eq!(s, joined(&c), "tone-mapped NV12 must not be converted again");
        assert!(!s.contains("hwdownload"));
        assert!(s.contains("-f rawvideo -pix_fmt nv12 -video_size 1920x1080 -framerate 60 -i \\\\.\\pipe\\vid"), "{s}");
        // frames are placed on the wall clock from the agreed start time, not stamped when FFmpeg happens to read them
        assert!(!s.contains("-use_wallclock_as_timestamps 1 -f rawvideo"), "{s}");
        assert!(s.contains("[0:v]setpts=PTS+(1700000000000000/(TB*1000000))+(17/1000)/TB,setparams=range=tv:colorspace=bt709"), "{s}");
        // with audio, the video input index follows the audio inputs
        c.audio = vec![AudioInput { pipe: "p".into(), sample_rate: 48000, channels: 2, label: "System".into() }];
        assert!(joined(&c).contains("[1:v]setpts="));
        assert!(joined(&c).contains("[0:a]asetpts"));
    }

    #[test]
    fn cursor_can_be_disabled() {
        let mut c = cfg();
        c.capture_cursor = false;
        assert!(joined(&c).contains("draw_mouse=0"));
    }

    #[test]
    fn bitrate_is_applied() {
        let s = joined(&cfg());
        assert!(s.contains("-b:v 20000k -maxrate 25000k -bufsize 40000k"));
    }
}
