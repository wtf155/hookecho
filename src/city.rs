//! Find a place by name, so a person can set their location without GPS.
//! Built-in list first (works offline), then an online search for smaller places.

use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub struct Match {
    pub label: String,
    pub position: (f64, f64),
}

const STATES: [(&str, &str); 51] = [
    ("AL", "Alabama"), ("AK", "Alaska"), ("AZ", "Arizona"), ("AR", "Arkansas"), ("CA", "California"),
    ("CO", "Colorado"), ("CT", "Connecticut"), ("DE", "Delaware"), ("DC", "District of Columbia"),
    ("FL", "Florida"), ("GA", "Georgia"), ("HI", "Hawaii"), ("ID", "Idaho"), ("IL", "Illinois"),
    ("IN", "Indiana"), ("IA", "Iowa"), ("KS", "Kansas"), ("KY", "Kentucky"), ("LA", "Louisiana"),
    ("ME", "Maine"), ("MD", "Maryland"), ("MA", "Massachusetts"), ("MI", "Michigan"), ("MN", "Minnesota"),
    ("MS", "Mississippi"), ("MO", "Missouri"), ("MT", "Montana"), ("NE", "Nebraska"), ("NV", "Nevada"),
    ("NH", "New Hampshire"), ("NJ", "New Jersey"), ("NM", "New Mexico"), ("NY", "New York"),
    ("NC", "North Carolina"), ("ND", "North Dakota"), ("OH", "Ohio"), ("OK", "Oklahoma"), ("OR", "Oregon"),
    ("PA", "Pennsylvania"), ("RI", "Rhode Island"), ("SC", "South Carolina"), ("SD", "South Dakota"),
    ("TN", "Tennessee"), ("TX", "Texas"), ("UT", "Utah"), ("VT", "Vermont"), ("VA", "Virginia"),
    ("WA", "Washington"), ("WV", "West Virginia"), ("WI", "Wisconsin"), ("WY", "Wyoming"),
];

/// "Moore, OK", "moore ok" and "Moore Oklahoma" -> ("moore", Some("oklahoma"));
/// "Des Moines" -> ("des moines", None).
fn split(query: &str) -> (String, Option<String>) {
    let full = |state: &str| -> Option<String> {
        let state = state.trim().to_lowercase();
        if state == "pr" || state == "puerto rico" {
            return Some("puerto rico".into());
        }
        STATES.iter().find(|(a, n)| a.to_lowercase() == state || n.to_lowercase() == state).map(|(_, n)| n.to_lowercase())
    };
    if let Some((name, state)) = query.split_once(',') {
        let state = state.trim();
        let wanted = full(state).or_else(|| (!state.is_empty()).then(|| state.to_lowercase()));
        return (name.trim().to_lowercase(), wanted);
    }
    // No comma: the last word or two may be the state, as long as a name is left.
    let words: Vec<&str> = query.split_whitespace().collect();
    for take in [2, 1] {
        if words.len() > take {
            if let Some(state) = full(&words[words.len() - take..].join(" ")) {
                return (words[..words.len() - take].join(" ").to_lowercase(), Some(state));
            }
        }
    }
    (query.trim().to_lowercase(), None)
}

/// Every US place in the built-in list (about 34,000): GeoNames places of 1,000+ people
/// (CC BY 4.0, via the all-the-cities package) plus smaller post-office towns from
/// kelvins/US-Cities-Database (MIT). Name, state code, latitude, longitude, population.
const PLACES: &str = include_str!("../assets/places.csv");

pub struct Place {
    pub name: &'static str,
    pub state: &'static str,
    pub position: (f64, f64),
    pub population: u32,
}

static ALL: std::sync::LazyLock<Vec<Place>> = std::sync::LazyLock::new(|| {
    PLACES
        .lines()
        .filter_map(|line| {
            let mut f = line.split(',');
            let (name, state) = (f.next()?, f.next()?);
            let position = (f.next()?.parse().ok()?, f.next()?.parse().ok()?);
            Some(Place { name, state, position, population: f.next()?.parse().ok()? })
        })
        .collect()
});

fn state_name(code: &str) -> &str {
    STATES.iter().find(|(c, _)| *c == code).map_or(if code == "PR" { "Puerto Rico" } else { code }, |(_, n)| n)
}

/// Matches in the built-in list: names that start with the text first, then ones that
/// contain it; bigger places first within each.
pub fn offline(query: &str) -> Vec<Match> {
    let (name, state) = split(query);
    if name.len() < 2 {
        return Vec::new();
    }
    let mut hits: Vec<(bool, &Place)> = ALL
        .iter()
        .filter(|p| state.as_ref().is_none_or(|s| state_name(p.state).to_lowercase().starts_with(s.as_str())))
        .filter_map(|p| {
            let n = p.name.to_lowercase();
            n.starts_with(&name).then_some((false, p)).or_else(|| (name.len() >= 3 && n.contains(&name)).then_some((true, p)))
        })
        .collect();
    hits.sort_by_key(|(contains, p)| (*contains, std::cmp::Reverse(p.population)));
    hits.into_iter().take(8).map(|(_, p)| Match { label: format!("{}, {}", p.name, p.state), position: p.position }).collect()
}

fn encode(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Read the answer of Open-Meteo's free geocoding service.
pub fn parse_online(json: &str) -> Result<Vec<Match>, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    // No "results" at all means nothing was found.
    let list = v["results"].as_array().cloned().unwrap_or_default();
    Ok(list
        .iter()
        .filter_map(|r| {
            let position = (r["latitude"].as_f64()?, r["longitude"].as_f64()?);
            let name = r["name"].as_str()?;
            let label = match r["admin1"].as_str() {
                Some(state) => format!("{name}, {state}"),
                None => name.to_string(),
            };
            Some(Match { label, position })
        })
        .collect())
}

/// United States places only, because warnings come from the National Weather Service.
pub fn online(query: &str) -> Result<Vec<Match>, String> {
    let name = split(query).0;
    if name.len() < 2 {
        return Ok(Vec::new());
    }
    let url = format!("https://geocoding-api.open-meteo.com/v1/search?name={}&count=8&language=en&format=json&countryCode=US", encode(&name));
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(15))).build().into();
    let mut response = agent.get(&url).header("User-Agent", crate::tiles::USER_AGENT).call().map_err(|e| e.to_string())?;
    let body = response.body_mut().with_config().limit(1_000_000).read_to_string().map_err(|e| e.to_string())?;
    parse_online(&body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_search_finds_small_towns_and_states() {
        assert_eq!(offline("greensburg, ks").first().map(|m| m.label.as_str()), Some("Greensburg, KS"));
        assert_eq!(offline("joplin, mo")[0].label, "Joplin, MO");
        assert_eq!(offline("Joplin, Missouri")[0].label, "Joplin, MO");
        assert_eq!(offline("moore, ok")[0].label, "Moore, OK");
        // Without a comma too, and a city whose name is also a state's stays whole.
        assert_eq!(offline("joplin mo")[0].label, "Joplin, MO");
        assert_eq!(offline("moore oklahoma")[0].label, "Moore, OK");
        assert_eq!(offline("springfield new mexico").len(), 0);
        assert_eq!(offline("kansas city mo")[0].label, "Kansas City, MO");
        assert!(offline("washington")[0].label.starts_with("Washington"));
        assert_eq!(offline("rolling fork")[0].label, "Rolling Fork, MS");
        assert_eq!(offline("des moi")[0].label, "Des Moines, IA");
        assert!(offline("springfield, mo").iter().all(|m| m.label.ends_with(", MO")));
        // The biggest place comes before smaller ones with the same start.
        assert_eq!(offline("new york")[0].label, "New York City, NY");
        assert!(offline("x").is_empty() && offline("zzzzqq").is_empty());
        assert!(ALL.len() > 30_000);
    }

    #[test]
    fn online_answers_are_read_and_odd_ones_ignored() {
        let json = r#"{"results":[{"name":"Moore","latitude":35.33,"longitude":-97.49,"admin1":"Oklahoma"},
            {"name":"Broken"},{"name":"Nowhere","latitude":1.0,"longitude":2.0}]}"#;
        let found = parse_online(json).unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!(found[0], Match { label: "Moore, Oklahoma".into(), position: (35.33, -97.49) });
        assert_eq!(found[1].label, "Nowhere");
        assert_eq!(parse_online("{}").unwrap(), Vec::new());
        assert!(parse_online("not json").is_err());
        assert_eq!(encode("St. Louis"), "St%2E%20Louis");
    }
}
