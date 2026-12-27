//! US towns from Natural Earth (public domain), largest first.

static DATA: &str = include_str!("../assets/towns.csv");

pub struct Town {
    pub name: &'static str,
    pub state: &'static str,
    pub position: (f64, f64),
    pub population: u32,
}

pub fn load() -> Vec<Town> {
    DATA.lines()
        .filter_map(|line| {
            let mut f = line.split(',');
            let (name, state) = (f.next()?, f.next()?);
            let position = (f.next()?.parse().ok()?, f.next()?.parse().ok()?);
            Some(Town { name, state, position, population: f.next()?.parse().ok()? })
        })
        .collect()
}
