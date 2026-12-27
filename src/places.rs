//! Places the user saved, one per line: latitude,longitude,name

use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub name: String,
    pub position: (f64, f64),
}

fn file() -> PathBuf {
    dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("hookecho/places.txt")
}

fn parse(text: &str) -> Vec<Place> {
    text.lines()
        .filter_map(|line| {
            let mut f = line.splitn(3, ',');
            let position = crate::location::parse(&format!("{},{}", f.next()?, f.next()?))?;
            Some(Place { name: f.next()?.trim().to_string(), position })
        })
        .collect()
}

fn text(list: &[Place]) -> String {
    list.iter()
        .map(|p| format!("{:.5},{:.5},{}\n", p.position.0, p.position.1, p.name.replace(['\n', '\r'], " ")))
        .collect()
}

pub fn load() -> Vec<Place> {
    std::fs::read_to_string(file()).map(|t| parse(&t)).unwrap_or_default()
}

pub fn save(list: &[Place]) -> std::io::Result<()> {
    let path = file();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, text(list))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survives_a_round_trip() {
        let list = vec![Place { name: "Gran's, by the river".into(), position: (41.5, -93.6) }];
        assert_eq!(parse(&text(&list)), list);
    }
}
