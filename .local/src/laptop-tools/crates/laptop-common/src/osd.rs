use std::path::PathBuf;
use std::process::Command;

use crate::hypr::write_atomic;

/// Lightning-bolt OSD notification category.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OsdKind {
    Brightness,
    Volume,
}

impl OsdKind {
    fn sync_hint(self) -> &'static str {
        match self {
            Self::Brightness => "x-canonical-private-synchronous:brightness",
            Self::Volume => "x-canonical-private-synchronous:volume",
        }
    }

    fn file_prefix(self) -> &'static str {
        match self {
            Self::Brightness => "osd_bright",
            Self::Volume => "osd_vol",
        }
    }
}

/// Render and cache the bolt OSD SVG in `/tmp`, returning its path.
pub fn ensure_bolt_svg(kind: OsdKind, percent: u32, muted: bool) -> std::io::Result<PathBuf> {
    let clamped = percent.min(100);
    let prefix = kind.file_prefix();
    let path = if muted {
        PathBuf::from(format!("/tmp/{prefix}_mute.svg"))
    } else {
        PathBuf::from(format!("/tmp/{prefix}_{clamped}.svg"))
    };

    if path.exists() {
        return Ok(path);
    }

    let svg = if muted {
        muted_svg()
    } else {
        active_svg(clamped)
    };
    write_atomic(&path, svg.as_bytes())?;
    Ok(path)
}

fn muted_svg() -> String {
    r##"<svg width="100" height="300" viewBox="0 0 100 300" xmlns="http://www.w3.org/2000/svg">
  <polygon points="70,0 10,180 55,180 25,300 90,130 45,130" fill="#1a1b26" stroke="#565f89" stroke-width="1" />
</svg>
"##
    .to_string()
}

fn active_svg(percent: u32) -> String {
    let h = 300 * percent / 100;
    let y = 300 - h;
    format!(
        r##"<svg width="100" height="300" viewBox="0 0 100 300" xmlns="http://www.w3.org/2000/svg">
  <defs>
    <clipPath id="fillClip">
      <rect x="0" y="{y}" width="100" height="{h}" />
    </clipPath>
    <linearGradient id="boltGrad" x1="0%" y1="0%" x2="0%" y2="100%">
      <stop offset="0%" stop-color="#ffffff" />
      <stop offset="40%" stop-color="#e0f2fe" />
      <stop offset="100%" stop-color="#3b82f6" />
    </linearGradient>
    <filter id="glow">
      <feGaussianBlur stdDeviation="3" result="coloredBlur"/>
      <feMerge>
        <feMergeNode in="coloredBlur"/>
        <feMergeNode in="SourceGraphic"/>
      </feMerge>
    </filter>
  </defs>
  <polygon points="70,0 10,180 55,180 25,300 90,130 45,130" fill="#1a1b26" stroke="#3b82f6" stroke-width="1" />
  <g clip-path="url(#fillClip)">
    <polygon points="70,0 10,180 55,180 25,300 90,130 45,130" fill="url(#boltGrad)" filter="url(#glow)">
      <animate attributeName="opacity" values="0.7;1.0;0.7" dur="0.2s" repeatCount="indefinite" />
    </polygon>
  </g>
</svg>
"##
    )
}

/// Send an OSD notification with `notify-send`.
pub fn send_osd(kind: OsdKind, percent: u32, muted: bool, label: &str) -> Result<(), String> {
    let svg = ensure_bolt_svg(kind, percent, muted)
        .map_err(|e| format!("failed to write OSD SVG: {e}"))?;
    let icon = svg.to_string_lossy();
    let sync = format!("string:{}", kind.sync_hint());
    let status = Command::new("notify-send")
        .args(["-a", "OSD", "-h", &sync, "-i", &icon, " ", label, "-t", "1000"])
        .status()
        .map_err(|e| format!("failed to run notify-send: {e}"))?;
    if !status.success() {
        return Err(format!("notify-send exited with {status}"));
    }
    Ok(())
}

/// Send a standard system notification.
pub fn send_system(title: &str, body: &str) -> Result<(), String> {
    let status = Command::new("notify-send")
        .args(["-a", "System", title, body])
        .status()
        .map_err(|e| format!("failed to run notify-send: {e}"))?;
    if !status.success() {
        return Err(format!("notify-send exited with {status}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_svg_contains_expected_clip_geometry() {
        let svg = active_svg(25);
        assert!(svg.contains(r#"<rect x="0" y="225" width="100" height="75" />"#));
    }

    #[test]
    fn muted_svg_has_dimmed_stroke() {
        assert!(muted_svg().contains("#565f89"));
    }
}
