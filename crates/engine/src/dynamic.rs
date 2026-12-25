//! Postman's `{{$name}}` variables. The common ones are covered; the rest of
//! Postman's faker catalogue is reported as undefined like any unknown name.
use fastrand::{alphanumeric, bool, choice, u8, u32};
use std::iter::repeat_with;

const FIRST_NAMES: &[&str] = &[
    "Ada", "Amir", "Chen", "Elena", "Femi", "Grace", "Hugo", "Ines", "Jonas", "Kavya", "Lena",
    "Mateo", "Nora", "Omar", "Priya", "Yuki",
];
const LAST_NAMES: &[&str] = &[
    "Adeyemi", "Berg", "Costa", "Dubois", "Fischer", "Garcia", "Haddad", "Ivanov", "Kim", "Lopez",
    "Nakamura", "Okafor", "Patel", "Rossi", "Silva", "Walker",
];
const WORDS: &[&str] = &[
    "alpha", "bridge", "cloud", "delta", "ember", "field", "garden", "harbor", "island", "jungle",
    "kernel", "lantern", "meadow", "nimbus", "orbit", "pixel", "quartz", "river", "signal",
    "tunnel",
];
const CITIES: &[&str] = &[
    "Accra", "Berlin", "Bogota", "Delhi", "Lagos", "Lima", "London", "Osaka", "Oslo", "Paris",
    "Seoul", "Toronto",
];
const COUNTRIES: &[(&str, &str)] = &[
    ("Brazil", "BR"),
    ("Canada", "CA"),
    ("France", "FR"),
    ("Germany", "DE"),
    ("Ghana", "GH"),
    ("India", "IN"),
    ("Japan", "JP"),
    ("Kenya", "KE"),
    ("Norway", "NO"),
    ("Peru", "PE"),
];
const COLORS: &[&str] = &[
    "red", "green", "blue", "yellow", "orange", "purple", "teal", "black", "white", "silver",
];

/// Every name [`generate`] knows, without the dollar sign.
pub const NAMES: &[&str] = &[
    "guid",
    "isoTimestamp",
    "randomAlphaNumeric",
    "randomBoolean",
    "randomCity",
    "randomColor",
    "randomCompanyName",
    "randomCountry",
    "randomCountryCode",
    "randomDomainName",
    "randomDomainWord",
    "randomEmail",
    "randomExampleEmail",
    "randomFileName",
    "randomFirstName",
    "randomFullName",
    "randomHexColor",
    "randomIP",
    "randomIPV6",
    "randomInt",
    "randomLastName",
    "randomLoremSentence",
    "randomLoremSlug",
    "randomLoremWord",
    "randomLoremWords",
    "randomMACAddress",
    "randomNoun",
    "randomPassword",
    "randomPhoneNumber",
    "randomPhrase",
    "randomPrice",
    "randomStreetAddress",
    "randomUUID",
    "randomUrl",
    "randomUserName",
    "randomWord",
    "randomWords",
    "timestamp",
];

/// A value for `$name`, given without the dollar sign.
pub(crate) fn generate(name: &str) -> Option<String> {
    let first = || pick(FIRST_NAMES);
    let last = || pick(LAST_NAMES);
    let word = || pick(WORDS);
    let domain = || format!("{}.example", word());
    let user = || format!("{}.{}{}", first(), last(), u32(1..100)).to_lowercase();
    Some(match name {
        "guid" | "randomUUID" => uuid::Uuid::new_v4().to_string(),
        "timestamp" => jiff::Timestamp::now().as_second().to_string(),
        "isoTimestamp" => jiff::Timestamp::now()
            .strftime("%Y-%m-%dT%H:%M:%S%.3fZ")
            .to_string(),
        "randomInt" => u32(0..=1000).to_string(),
        "randomBoolean" => bool().to_string(),
        "randomAlphaNumeric" => alphanumeric().to_ascii_lowercase().to_string(),
        "randomPassword" => repeat_with(alphanumeric).take(15).collect(),
        "randomIP" => format!("{}.{}.{}.{}", u8(1..=254), u8(..), u8(..), u8(1..=254)),
        "randomIPV6" => repeat_with(|| format!("{:04x}", fastrand::u16(..)))
            .take(8)
            .collect::<Vec<_>>()
            .join(":"),
        "randomMACAddress" => repeat_with(|| format!("{:02x}", u8(..)))
            .take(6)
            .collect::<Vec<_>>()
            .join(":"),
        "randomHexColor" => format!("#{:06x}", u32(0..=0xff_ffff)),
        "randomColor" => pick(COLORS).into(),
        "randomFirstName" => first().into(),
        "randomLastName" => last().into(),
        "randomFullName" => format!("{} {}", first(), last()),
        "randomUserName" => user(),
        "randomEmail" | "randomExampleEmail" => format!("{}@{}", user(), domain()),
        "randomPhoneNumber" => format!("{}-555-{:04}", u32(200..1000), u32(0..10_000)),
        "randomCity" => pick(CITIES).into(),
        "randomCountry" => choice(COUNTRIES)?.0.into(),
        "randomCountryCode" => choice(COUNTRIES)?.1.into(),
        "randomStreetAddress" => format!("{} {} Street", u32(1..1000), last()),
        "randomCompanyName" => format!("{} Ltd", last()),
        "randomPrice" => format!("{}.{:02}", u32(0..1000), u32(0..100)),
        "randomWord" | "randomLoremWord" | "randomNoun" | "randomLoremSlug" => word().into(),
        "randomWords" | "randomLoremWords" => format!("{} {} {}", word(), word(), word()),
        "randomLoremSentence" | "randomPhrase" => {
            format!("The {} {} crosses the {}.", word(), word(), word())
        }
        "randomDomainName" => domain(),
        "randomDomainWord" => word().into(),
        "randomUrl" => format!("https://{}", domain()),
        "randomFileName" => format!("{}_{}.txt", word(), word()),
        _ => return None,
    })
}

fn pick(options: &'static [&'static str]) -> &'static str {
    choice(options).copied().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_listed_name_has_a_value() {
        for name in super::NAMES {
            assert!(super::generate(name).is_some(), "{name}");
        }
    }
}
