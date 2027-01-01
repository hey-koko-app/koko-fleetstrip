//! The four seasons as backgrounds: which it is now, (`scene`) what each looks
//! like, and (`scatter`) what flies up where one is clicked.

pub mod scatter;
pub mod scene;

use crate::feeds::weather;
use crate::lunar;
use crate::timefmt::{LocalTime, days_from_civil};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Season {
    Spring,
    Summer,
    Autumn,
    Winter,
}

impl Season {
    pub const ALL: [Season; 4] = [Season::Spring, Season::Summer, Season::Autumn, Season::Winter];

    /// The season it is, where this computer's time zone is.
    pub fn now() -> Season {
        let now = LocalTime::now();
        Season::on(now.year, now.month, now.day, weather::zone_name().is_some_and(|z| southern(&z)))
    }

    /// The season on a date, as the solar terms begin them: spring on Start of
    /// Spring (early February), summer on Start of Summer (early May), and so
    /// on; the opposite one south of the equator.
    pub fn on(year: i32, month: u32, day: u32, southern: bool) -> Season {
        let today = days_from_civil(year, month, day);
        // Start of Spring is the third term of the year, and a season has six.
        let begun = (0..4).filter(|i| lunar::term_day(year, 2 + 6 * i).unwrap_or_else(|| days_from_civil(year, 2 + 3 * *i as u32, 6)) <= today).count();
        // Before Start of Spring, it is still last year's winter.
        Season::ALL[(begun + 3 + if southern { 2 } else { 0 }) % 4]
    }
}

/// Whether the time zone called `zone`, such as Australia/Sydney, is south of the equator.
pub fn southern(zone: &str) -> bool {
    let (area, place) = zone.split_once('/').unwrap_or(("", zone));
    match area {
        "Australia" | "Antarctica" => true,
        "Africa" => AFRICA.contains(&place),
        // Argentina/Ushuaia and the like, too.
        "America" => place.starts_with("Argentina/") || AMERICA.contains(&place),
        "Asia" => ASIA.contains(&place),
        "Atlantic" => ATLANTIC.contains(&place),
        "Indian" => !INDIAN_NORTH.contains(&place),
        "Pacific" => !PACIFIC_NORTH.contains(&place),
        _ => false,
    }
}

// From the time zone database's zone.tab, by latitude, and the older names still in use.
const AFRICA: [&str; 17] = [
    "Blantyre", "Brazzaville", "Bujumbura", "Dar_es_Salaam", "Gaborone", "Harare", "Johannesburg", "Kigali", "Kinshasa", "Luanda", "Lubumbashi",
    "Lusaka", "Maputo", "Maseru", "Mbabane", "Nairobi", "Windhoek",
];
const AMERICA: [&str; 35] = [
    "Araguaina", "Asuncion", "Bahia", "Belem", "Buenos_Aires", "Campo_Grande", "Catamarca", "Cordoba", "Coyhaique", "Cuiaba", "Eirunepe",
    "Fortaleza", "Guayaquil", "Jujuy", "La_Paz", "Lima", "Maceio", "Manaus", "Mendoza", "Montevideo", "Noronha", "Porto_Acre", "Porto_Velho",
    "Punta_Arenas", "Recife", "Rio_Branco", "Rosario", "Santarem", "Santiago", "Sao_Paulo", "Tucuman", "Ushuaia", "Salta", "San_Juan", "San_Luis",
];
const ASIA: [&str; 6] = ["Dili", "Jakarta", "Jayapura", "Makassar", "Pontianak", "Ujung_Pandang"];
const ATLANTIC: [&str; 3] = ["South_Georgia", "St_Helena", "Stanley"];
const INDIAN_NORTH: [&str; 1] = ["Maldives"];
const PACIFIC_NORTH: [&str; 16] = [
    "Chuuk", "Guam", "Honolulu", "Johnston", "Kiritimati", "Kosrae", "Kwajalein", "Majuro", "Midway", "Palau", "Pohnpei", "Ponape",
    "Saipan", "Tarawa", "Truk", "Wake",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seasons_begin_on_their_solar_terms() {
        let on = |month, day| Season::on(2026, month, day, false);
        assert_eq!((on(1, 1), on(2, 3), on(2, 4)), (Season::Winter, Season::Winter, Season::Spring));
        assert_eq!((on(5, 4), on(5, 5)), (Season::Spring, Season::Summer));
        assert_eq!((on(8, 6), on(8, 7)), (Season::Summer, Season::Autumn));
        assert_eq!((on(11, 6), on(11, 7), on(12, 31)), (Season::Autumn, Season::Winter, Season::Winter));
        // Beyond the tables too.
        assert_eq!((Season::on(2300, 1, 9, false), Season::on(2300, 7, 1, false)), (Season::Winter, Season::Summer));
    }

    #[test]
    fn seasons_are_the_other_way_round_in_the_south() {
        assert_eq!((Season::on(2026, 12, 29, true), Season::on(2026, 7, 1, true)), (Season::Summer, Season::Winter));
        for zone in ["Australia/Sydney", "Pacific/Auckland", "America/Sao_Paulo", "America/Argentina/Ushuaia", "Africa/Johannesburg", "Indian/Mauritius"] {
            assert!(southern(zone), "{zone}");
        }
        for zone in ["Asia/Shanghai", "America/Chicago", "Pacific/Honolulu", "Europe/London", "Africa/Cairo", "Atlantic/Reykjavik", "UTC", ""] {
            assert!(!southern(zone), "{zone}");
        }
    }

    /// The lists against the system's own table, where there is one.
    #[test]
    fn zones_are_south_as_the_time_zone_database_has_them() {
        let Ok(table) = std::fs::read_to_string("/usr/share/zoneinfo/zone.tab") else { return };
        for line in table.lines().filter(|l| !l.starts_with('#')) {
            let mut fields = line.split('\t').skip(1);
            let (Some(place), Some(zone)) = (fields.next(), fields.next()) else { continue };
            assert_eq!(southern(zone), place.starts_with('-'), "{zone} {place}");
        }
    }
}
