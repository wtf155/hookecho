//! Where the user is, from the operating system's location service. Nothing is sent anywhere
//! by this program. A saved position is used when the system cannot tell.

use std::path::PathBuf;
#[cfg(not(windows))]
use std::process::Command;

fn file() -> PathBuf {
    dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("hookecho/location.txt")
}

pub fn parse(text: &str) -> Option<(f64, f64)> {
    let (lat, lon) = text.trim().split_once(',')?;
    let p: (f64, f64) = (lat.trim().parse().ok()?, lon.trim().parse().ok()?);
    (p.0.abs() <= 90.0 && p.1.abs() <= 180.0).then_some(p)
}

pub fn saved() -> Option<(f64, f64)> {
    parse(&std::fs::read_to_string(file()).ok()?)
}

pub fn save(p: (f64, f64)) -> std::io::Result<()> {
    let path = file();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, format!("{:.5},{:.5}", p.0, p.1))
}

/// Windows Location Services, asked through PowerShell.
#[cfg(target_os = "windows")]
pub fn system() -> Result<(f64, f64), String> {
    use std::os::windows::process::CommandExt;
    const SCRIPT: &str = "Add-Type -AssemblyName System.Device; \
        $w = New-Object System.Device.Location.GeoCoordinateWatcher; $w.Start(); $n = 0; \
        while ($w.Position.Location.IsUnknown -and $w.Permission -ne 'Denied' -and $n -lt 100) { Start-Sleep -Milliseconds 100; $n++ } \
        if (-not $w.Position.Location.IsUnknown) { $p = $w.Position.Location; \
        [string]::Format([Globalization.CultureInfo]::InvariantCulture, '{0},{1}', $p.Latitude, $p.Longitude) }";
    let out = crate::sound::quiet("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        // No console window.
        .creation_flags(0x0800_0000)
        .output()
        .map_err(|e| e.to_string())?;
    parse(&String::from_utf8_lossy(&out.stdout)).ok_or_else(|| "turn on Location in Windows Settings, Privacy".into())
}

/// GeoClue, through the `where-am-i` demo program that distributions package.
#[cfg(not(target_os = "windows"))]
pub fn system() -> Result<(f64, f64), String> {
    let program = ["/usr/libexec/geoclue-2.0/demos/where-am-i", "/usr/lib/geoclue-2.0/demos/where-am-i"]
        .into_iter()
        .find(|p| std::path::Path::new(p).exists())
        .ok_or("GeoClue's where-am-i is not installed (see README)")?;
    let out = Command::new(program).args(["-t", "10"]).output().map_err(|e| e.to_string())?;
    parse_geoclue(&String::from_utf8_lossy(&out.stdout)).ok_or_else(|| "GeoClue could not find a position".into())
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
fn parse_geoclue(text: &str) -> Option<(f64, f64)> {
    let field = |name: &str| {
        let line = text.lines().rev().find(|l| l.trim_start().starts_with(name))?;
        line.split_once(':')?.1.trim().trim_end_matches('°').replace(',', ".").parse::<f64>().ok()
    };
    parse(&format!("{},{}", field("Latitude")?, field("Longitude")?))
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_positions() {
        assert_eq!(super::parse("41.5,-93.6\n"), Some((41.5, -93.6)));
        assert_eq!(super::parse("999,0"), None);
        let out = "New location:\nLatitude:    41.600000°\nLongitude:   -93.600000°\nAccuracy:    25.000000 meters\n";
        assert_eq!(super::parse_geoclue(out), Some((41.6, -93.6)));
    }
}
