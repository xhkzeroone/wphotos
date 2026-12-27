//! What the info panel shows: file size and dates, and a few EXIF fields of the camera.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::time::SystemTime;

use exif::{In, Tag, Value};

/// EXIF fields worth showing: (locale key, value).
#[derive(Clone, Default, Debug)]
pub struct Exif {
    pub fields: Vec<(&'static str, String)>,
}

fn ascii(f: &exif::Field) -> Option<String> {
    match &f.value {
        Value::Ascii(v) => {
            let s = v
                .iter()
                .map(|b| {
                    String::from_utf8_lossy(b)
                        .trim()
                        .trim_matches('\0')
                        .to_string()
                })
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            (!s.is_empty()).then_some(s)
        }
        _ => None,
    }
}

fn degrees(f: &exif::Field) -> Option<f64> {
    match &f.value {
        Value::Rational(v) if v.len() >= 3 => {
            Some(v[0].to_f64() + v[1].to_f64() / 60.0 + v[2].to_f64() / 3600.0)
        }
        _ => None,
    }
}

pub fn read_exif(path: &Path) -> Exif {
    let mut out = Exif::default();
    let Ok(f) = File::open(path) else { return out };
    let Ok(e) = exif::Reader::new().read_from_container(&mut BufReader::new(f)) else {
        return out;
    };
    let get = |t: Tag| e.get_field(t, In::PRIMARY);
    let shown = |t: Tag| get(t).map(|f| f.display_value().with_unit(&e).to_string());
    if let Some(d) = get(Tag::DateTimeOriginal)
        .or(get(Tag::DateTime))
        .and_then(ascii)
    {
        // "2024:06:01 14:22:10" -> "2024-06-01 14:22:10"
        let d = match d.split_once(' ') {
            Some((day, time)) => format!("{} {time}", day.replace(':', "-")),
            None => d,
        };
        out.fields.push(("exif.taken", d));
    }
    let make = get(Tag::Make).and_then(ascii).unwrap_or_default();
    let model = get(Tag::Model).and_then(ascii).unwrap_or_default();
    let camera = if model.to_lowercase().starts_with(&make.to_lowercase()) {
        model
    } else {
        format!("{make} {model}").trim().to_string()
    };
    if !camera.is_empty() {
        out.fields.push(("exif.camera", camera));
    }
    if let Some(l) = get(Tag::LensModel).and_then(ascii) {
        out.fields.push(("exif.lens", l));
    }
    if let Some(v) = shown(Tag::ExposureTime) {
        out.fields.push(("exif.exposure", v));
    }
    if let Some(v) = shown(Tag::FNumber) {
        out.fields.push(("exif.aperture", v));
    }
    if let Some(v) = get(Tag::PhotographicSensitivity).and_then(|f| f.value.get_uint(0)) {
        out.fields.push(("exif.iso", format!("ISO {v}")));
    }
    if let Some(v) = shown(Tag::FocalLength) {
        out.fields.push(("exif.focal", v));
    }
    if let (Some(la), Some(lo)) = (
        get(Tag::GPSLatitude).and_then(degrees),
        get(Tag::GPSLongitude).and_then(degrees),
    ) {
        let ns = get(Tag::GPSLatitudeRef)
            .and_then(ascii)
            .unwrap_or("N".into());
        let ew = get(Tag::GPSLongitudeRef)
            .and_then(ascii)
            .unwrap_or("E".into());
        out.fields
            .push(("exif.gps", format!("{la:.5}° {ns}, {lo:.5}° {ew}")));
    }
    out
}

/// "3.4 MB" (powers of 1024, like Dolphin and Windows).
pub fn human_size(n: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", U[i])
    }
}

/// Local time as "2026-12-27 10:30".
pub fn local_time(t: SystemTime) -> String {
    let secs = match t.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(d) => d.as_secs() as libc::time_t,
        Err(_) => return String::new(),
    };
    // SAFETY: localtime_r writes only into `tm`.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&secs, &mut tm) }.is_null() {
        return String::new();
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min
    )
}
