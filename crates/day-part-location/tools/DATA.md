# Country estimate tables

`generate-geoguess.py` generates the crate's symbolic lookup constants. They are compiled into the headless library so any Rust host can call the estimator. A release build needs no download or database reader.

Run `python3 tools/generate-geoguess.py user-country.csv tzdata.tar.gz core.zip` from this crate using these inputs:

- IP ranges from the [sapics/ip-location-db user-country release](https://github.com/sapics/ip-location-db/releases/download/latest/user-country.csv), [PDDL-1.0](https://opendatacommons.org/licenses/pddl/1-0/). The 2026-12-06 UTC GitHub release asset ID is `839145455`, with SHA-256 `3a33cced94ec2af0f7242ae668ccf61763b86df447bdeeea9273ea392bf48030`. This is a daily feed. Day retains IPv4 /16 prefixes with at least 99% agreement across the entire block. Within 2000::/3 it takes the largest 523 country-uniform runs of whole IPv6 /32s by address coverage. Each seven-byte row stores a starting /32, the number of additional /32s, and a country index. Omitted prefixes produce no IP evidence.
- Country and zone identifiers from the [IANA 2026f release](https://data.iana.org/time-zones/releases/tzdata2026f.tar.gz). The zone and link tables are public domain. The original geographic identifier takes precedence within a shared time-rule group.
- Language populations from [Unicode CLDR 48](https://unicode.org/Public/cldr/48/core.zip), © Unicode, Inc., [Unicode-3.0](https://www.unicode.org/license.txt). The table selects the three largest reported speaker populations per language or script. These are weak preference hints. See `UNICODE-LICENSE.txt`.
