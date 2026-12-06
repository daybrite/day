// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

//! Offline country estimates from device settings and locally available network evidence.

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;

mod res {
    pub(super) mod assets;
}
use res::assets;
mod platform;

/// An observation that contributed to a country's rank.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Evidence {
    /// Country of a serving or nearby cellular network.
    ServingNetwork,
    /// Country associated with a public address on a local interface.
    IpPrefix,
    /// Territory associated with the configured IANA time zone.
    TimeZone,
    /// Country of the SIM provider.
    SimCountry,
    /// Explicit region in device preferences.
    Region,
    /// Language preference and its distribution across territories.
    Language,
}

/// One possible current country or territory. Scores are heuristic, with room for unknowns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    /// Uppercase two-letter territory code (including XK for Kosovo).
    pub country: &'static str,
    /// Strength of the combined evidence on a 0–100 scale, not a calibrated probability.
    pub confidence_percent: u8,
    /// Distinct sources supporting this country.
    pub evidence: Vec<Evidence>,
}

/// Rank up to five countries from a fresh snapshot. An empty list means insufficient evidence.
/// This one-shot call does not use a geocoder, location services, or a network request.
#[must_use]
pub fn estimate() -> Vec<Candidate> {
    rank(&platform::snapshot())
}

#[derive(Default)]
struct Signals {
    zone: String,
    region: String,
    locales: Vec<String>,
    networks: Vec<String>,
    sim: String,
    addresses: Vec<IpAddr>,
}

impl Signals {
    /// The mobile collectors send newline-delimited, tagged OS identifiers.
    #[cfg(any(target_os = "ios", target_os = "android", target_os = "macos"))]
    fn parse(snapshot: &str) -> Self {
        let mut out = Self::default();
        for (kind, value) in snapshot.lines().filter_map(|line| line.split_once('=')) {
            match kind {
                "zone" => value.clone_into(&mut out.zone),
                "region" => value.clone_into(&mut out.region),
                "locale" => out.locales.push(value.to_owned()),
                "network" => out.networks.push(value.to_owned()),
                "sim" => value.clone_into(&mut out.sim),
                "ip" => out.addresses.extend(value.parse::<IpAddr>()),
                _ => {}
            }
        }
        out
    }
}

fn country(index: u8) -> Option<&'static str> {
    let start = usize::from(index.checked_sub(1)?) * 2;
    assets::COUNTRIES.get(start..start + 2)
}

fn canonical(code: &str) -> Option<&'static str> {
    if code.len() != 2 || !code.is_ascii() {
        return None;
    }
    let key = code.to_ascii_uppercase();
    let index = assets::COUNTRIES
        .as_bytes()
        .as_chunks::<2>()
        .0
        .binary_search_by(|c| c.as_slice().cmp(key.as_bytes()))
        .ok()?;
    country(u8::try_from(index + 1).ok()?)
}

fn ip_country(address: IpAddr) -> Option<&'static str> {
    match address.to_canonical() {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            if ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_documentation()
                || a == 0
                || a >= 224
                || (a == 100 && (64..128).contains(&b))
                || (a == 198 && matches!(b, 18 | 19))
                || (a == 192 && ((b == 0 && c == 0) || (b == 88 && c == 99)))
            {
                return None;
            }
            country(assets::IPV4[usize::from(u16::from_be_bytes([a, b]))])
        }
        IpAddr::V6(ip) => {
            let bytes = ip.octets();
            let [first, second, ..] = ip.segments();
            if !(0x2000..0x4000).contains(&first)
                || first == 0x2002
                || (first == 0x2001 && (second < 0x0200 || second == 0x0db8))
                || (first == 0x3fff && second < 0x1000)
            {
                return None;
            }
            let key = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            let runs = assets::IPV6.as_chunks::<7>().0;
            let end = runs.partition_point(|&r| ipv6_run(r).0 <= key);
            let row = runs.get(end.checked_sub(1)?)?;
            let (_, last) = ipv6_run(*row);
            (key <= last).then(|| country(row[6])).flatten()
        }
    }
}

fn ipv6_run(row: [u8; 7]) -> (u32, u32) {
    let first = u32::from_be_bytes([row[0], row[1], row[2], row[3]]);
    let span = u16::from_be_bytes([row[4], row[5]]);
    (first, first + u32::from(span))
}

fn lookup(table: &'static [(&str, &str)], key: &str) -> &'static str {
    table
        .binary_search_by_key(&key, |&(name, _)| name)
        .map_or("", |i| table[i].1)
}

#[derive(Default)]
struct Votes {
    current: u32,
    preference: u32,
    evidence: Vec<Evidence>,
}

impl Votes {
    fn add(&mut self, source: Evidence, weight: u32) {
        if !self.evidence.contains(&source) {
            self.evidence.push(source);
        }
        match source {
            Evidence::SimCountry | Evidence::Language | Evidence::Region => {
                self.preference = self.preference.max(weight);
            }
            _ => self.current += weight,
        }
    }
    fn weight(&self) -> u32 {
        self.current + self.preference
    }
}

type Ballot = BTreeMap<&'static str, Votes>;

fn preferences(s: &Signals, ballot: &mut Ballot) {
    let mut vote = |code: &str, evidence, weight| {
        if let Some(cc) = canonical(code) {
            ballot.entry(cc).or_default().add(evidence, weight);
        }
    };
    vote(&s.sim, Evidence::SimCountry, 15);
    vote(&s.region, Evidence::Region, 20);
    for (priority, locale) in [1, 2, 3].into_iter().zip(&s.locales) {
        let mut tags = locale.split(['-', '_']);
        let language = tags.next().unwrap_or_default().to_ascii_lowercase();
        let mut script = None;
        for tag in tags.take_while(|t| t.len() > 1) {
            if tag.len() == 4 {
                script = Some(tag);
            }
            if tag.len() == 2 {
                vote(tag, Evidence::Region, 16 / priority);
                break;
            }
        }
        let mut countries = script.map_or("", |t| {
            lookup(assets::LANGUAGES, &format!("{language}-{t}"))
        });
        if countries.is_empty() {
            countries = lookup(assets::LANGUAGES, &language);
        }
        for (weight, cc) in [4, 3, 2].into_iter().zip(countries.split_whitespace()) {
            vote(cc, Evidence::Language, (weight / priority).max(1));
        }
    }
}

fn rank(s: &Signals) -> Vec<Candidate> {
    let mut ballot = Ballot::new();
    preferences(s, &mut ballot);
    let networks: BTreeSet<_> = s.networks.iter().filter_map(|c| canonical(c)).collect();
    let ips: BTreeSet<_> = s.addresses.iter().copied().filter_map(ip_country).collect();
    for (countries, source, weight) in [
        (&networks, Evidence::ServingNetwork, 145),
        (&ips, Evidence::IpPrefix, 65),
    ] {
        let count = u32::try_from(countries.len()).expect("bounded by the territory table");
        for &cc in countries {
            ballot.entry(cc).or_default().add(source, weight / count);
        }
    }
    let zone = lookup(assets::ZONES, &s.zone);
    for (index, cc) in zone.split_whitespace().enumerate() {
        if let Some(cc) = canonical(cc) {
            // Android can derive both its named zone and network country from the same tower.
            let weight = match (networks.is_empty(), index) {
                (true, 0) => 38,
                (true, _) => 6,
                (false, 0) => 9,
                (false, _) => 2,
            };
            ballot
                .entry(cc)
                .or_default()
                .add(Evidence::TimeZone, weight);
        }
    }
    // Keep a residual for unknown countries and travel. A lone preference can never win by default.
    let unknown = if networks.is_empty() { 38 } else { 20 };
    let total = unknown + ballot.values().map(Votes::weight).sum::<u32>();
    let mut ranked: Vec<_> = ballot.into_iter().collect();
    ranked.sort_by_key(|(cc, v)| (std::cmp::Reverse(v.weight()), *cc));
    ranked
        .into_iter()
        .take(5)
        .filter_map(|(country, votes)| {
            let confidence_percent =
                u8::try_from((100 * votes.weight() + total / 2) / total).ok()?;
            (confidence_percent > 0).then_some(Candidate {
                country,
                confidence_percent,
                evidence: votes.evidence,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_boundaries_and_special_addresses() {
        // Synthetic lookup fixtures in country-labelled blocks of the December 2026 snapshot.
        for (ip, expected) in [
            ("1.3.0.0", Some("CN")),
            ("1.3.255.255", Some("CN")),
            ("::ffff:2.3.4.5", Some("FR")),
            ("2408:4000::", Some("CN")),
            ("2408:43ff:ffff:ffff:ffff:ffff:ffff:ffff", Some("CN")),
            ("10.1.2.3", None),
            ("100.64.0.1", None),
            ("192.0.2.42", None),
            ("fe80::1", None),
            ("2001:db8::1", None),
            ("2002:0103:0001::1", None),
        ] {
            assert_eq!(ip_country(ip.parse().unwrap()), expected, "{ip}");
        }
        assert_eq!(assets::IPV4.len(), 65_536);
        assert_eq!(assets::IPV6.len(), 3_661);
        let runs = assets::IPV6.as_chunks::<7>().0;
        assert!(runs.iter().all(|r| country(r[6]).is_some()));
        assert!(runs.windows(2).all(|p| ipv6_run(p[0]).1 < ipv6_run(p[1]).0));
    }

    #[test]
    fn traveler_and_duplicate_signals() {
        let mut s = Signals {
            networks: vec!["cn".into()],
            sim: "fr".into(),
            zone: "Asia/Shanghai".into(),
            locales: vec!["fr-FR".into()],
            addresses: vec!["1.3.4.5".parse().unwrap()],
            ..Signals::default()
        };
        let ranked = rank(&s);
        assert_eq!(ranked[0].country, "CN");
        assert!(ranked[0].confidence_percent >= 80);
        assert!(ranked[0].evidence.contains(&Evidence::ServingNetwork));
        s.networks.push("CN".into());
        s.addresses.push("1.3.4.6".parse().unwrap());
        assert_eq!(rank(&s), ranked);
        s.networks.push("hk".into());
        assert!(rank(&s)[0].confidence_percent < ranked[0].confidence_percent);
    }

    #[test]
    fn settings_only_shortlist_and_abstention() {
        let s = Signals {
            zone: "Europe/Brussels".into(),
            region: "FR".into(),
            locales: vec!["fr-FR".into()],
            ..Signals::default()
        };
        let ranked = rank(&s);
        assert_eq!((ranked[0].country, ranked[1].country), ("BE", "FR"));
        assert!(ranked.iter().any(|c| c.country == "LU"));
        assert!(ranked[0].confidence_percent < 50);
        assert_eq!(
            lookup(assets::ZONES, "Europe/Amsterdam")
                .split_whitespace()
                .next(),
            Some("NL")
        );
        let empty = Signals {
            zone: "GMT+08:00".into(),
            locales: vec!["und-u-rg-cnzzzz".into()],
            sim: "--".into(),
            ..Signals::default()
        };
        assert_eq!(rank(&empty), Vec::<Candidate>::new());
    }
}
