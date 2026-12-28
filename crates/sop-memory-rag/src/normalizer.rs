const TYPO: &[(&str, &str)] = &[
    ("qoute", "quote"),
    ("quoute", "quote"),
    ("qoutes", "quotes"),
    ("agrement", "agreement"),
    ("aggrement", "agreement"),
    ("modif", "modify"),
    ("instal", "install"),
    ("changge", "change"),
    ("sertipikat", "sertifikat"),
    ("sertifkat", "sertifikat"),
    ("konfig", "konfigurasi"),
    ("konfiguras", "konfigurasi"),
    ("suspnd", "suspend"),
    ("resum", "resume"),
    ("validas", "validasi"),
];

const OPS: &[(&str, &str)] = &[
    ("ao", "activation order"),
    ("mo", "modify order"),
    ("oli", "order line item"),
    ("sn", "serial number"),
    ("baso", "berita acara siap operasi"),
    ("atribut", "attribute"),
    ("cadangan", "backup"),
    ("backup", "cadangan"),
];

// Change procedures describe a configuration backup by its role in rollback.
// Keep this vocabulary separate from general backup and spare-link queries.
const CHANGE_BACKUP: &str = "arsip konfigurasi layanan terdampak untuk rollback";

fn is_strong_product_marker(word: &str) -> bool {
    matches!(word, "ncx" | "siebel" | "ebis" | "wibs")
}

fn is_config_term(word: &str) -> bool {
    matches!(word, "konfigurasi" | "konfig" | "konfiguras")
}

fn is_backup_term(word: &str) -> bool {
    matches!(word, "cadangan" | "backup")
}

fn has_config_backup_phrase(words: &[&str]) -> bool {
    words.windows(2).any(|pair| {
        (is_config_term(pair[0]) && is_backup_term(pair[1]))
            || (is_backup_term(pair[0]) && is_config_term(pair[1]))
    })
}

fn is_error_code(word: &str) -> bool {
    // Match the hyphenated error shapes in tokens.rs. Prefixes followed by
    // ordinary words or version labels (e.g. ORA-v2) are not incident evidence.
    let Some((prefix, suffix)) = word.split_once('-') else {
        return false;
    };
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    match prefix {
        "ora" => matches!(suffix.len(), 4 | 5) && digits(suffix),
        "tns" => suffix.len() == 5 && digits(suffix),
        "osb" => suffix.len() == 6 && digits(suffix),
        "sbl" => suffix.split_once('-').is_some_and(|(component, code)| {
            component.len() == 3
                && component.bytes().all(|b| b.is_ascii_alphabetic())
                && code.len() == 5
                && digits(code)
        }),
        _ => false,
    }
}

fn contains_phrase(words: &[&str], phrase: &str) -> bool {
    words
        .windows(phrase.split_whitespace().count())
        .any(|window| window.iter().copied().eq(phrase.split_whitespace()))
}

// Keep paths, URLs, extensions and incident codes intact. A period ends a
// sentence only at the end of a token. Newlines also separate session slots.
fn terms(lower: &str) -> Vec<Vec<&str>> {
    let mut clauses = Vec::new();
    let mut words = Vec::new();
    let brackets = ['(', ')', '[', ']', '{', '}', '"', '\'', '<', '>'];
    for part in lower.split_inclusive(|c: char| c.is_whitespace() || matches!(c, ';' | '?' | '!')) {
        let token = part.trim_end().trim_matches(brackets);
        let word = token
            .trim_end_matches(['.', ',', ':', ';', '?', '!'])
            .trim_matches(brackets);
        if word.chars().any(char::is_alphanumeric) {
            words.push(word);
        }
        if !words.is_empty()
            && (part.ends_with(['\n', '\r', ';', '?', '!']) || token.ends_with('.'))
        {
            clauses.push(std::mem::take(&mut words));
        }
    }
    if !words.is_empty() {
        clauses.push(words);
    }
    clauses
}

fn has_oos_veto(words: &[&str]) -> bool {
    words.iter().any(|w| {
        matches!(
            *w,
            "cuti" | "parkir" | "resep" | "recipe" | "cuaca" | "leave" | "motor"
        )
    }) || contains_phrase(words, "slip gaji")
}

// Ambiguous keys and misspellings cannot corroborate one another.
fn operational(words: &[&str]) -> bool {
    words.iter().copied().any(is_error_code)
        || (words.iter().copied().any(is_strong_product_marker)
            && (words.contains(&"cek")
                || contains_phrase(words, "tiket perubahan")
                || has_config_backup_phrase(words)
                || words.windows(2).any(|pair| {
                    matches!(
                        pair,
                        ["modify" | "modif", "agreement" | "agrement" | "aggrement"]
                    )
                })))
}

// A domain phrase covers its own spelling and adjacent operational target.
// It never grants permission to expand the rest of the clause.
fn anchored(words: &[&str], i: usize) -> bool {
    let before = &words[..i];
    let after = &words[i + 1..];
    match words[i] {
        "qoute" | "quoute" => matches!(after, ["new", "install" | "instal", ..]),
        "instal" => matches!(before, [.., "quote" | "qoute" | "quoute", "new"]),
        "agrement" | "aggrement" => {
            after.starts_with(&["order"])
                && matches!(
                    before,
                    [
                        ..,
                        "quote" | "qoute" | "quoute",
                        "new",
                        "install" | "instal"
                    ]
                )
        }
        "ao" | "mo" | "oli" | "baso" | "sn" | "atribut" | "konfig" | "konfiguras" => {
            matches!(
                before,
                [.., "wms", "provisioning" | "ssid"]
                    | [.., "ssid", "wms"]
                    | [.., "ssid", "venue", "wms"]
                    | [.., "eai", "scone"]
                    | [.., "scone", "eai"]
            ) || matches!(
                after,
                ["ssid", "venue", "wms", ..] | ["ssid", "wms", ..] | ["wms", "ssid", ..]
            )
        }
        _ => false,
    }
}

/// Preserve multi-word typo corrections for session consumers that inspect phrases
/// before retrieval. Single terms and operational synonyms belong to the engine.
pub fn append_ncx_typo_phrases(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    let clauses = terms(&lower);
    let mut out = raw.to_owned();
    let mut emitted = std::collections::HashSet::new();
    for words in &clauses {
        if has_oos_veto(words) {
            continue;
        }
        let ops = operational(words);
        for (i, word) in words.iter().enumerate() {
            let Some((_, correction)) = TYPO.iter().find(|(key, _)| key == word) else {
                continue;
            };
            if !(ops || anchored(words, i)) || clauses.iter().any(|c| c.contains(correction)) {
                continue;
            }
            let suffix = words[i + 1..]
                .iter()
                .take_while(|w| {
                    matches!(
                        **w,
                        "new"
                            | "install"
                            | "modify"
                            | "order"
                            | "disconnect"
                            | "suspend"
                            | "resume"
                    )
                })
                .copied()
                .collect::<Vec<_>>();
            if !suffix.is_empty() {
                let phrase = format!(" {correction} {}", suffix.join(" "));
                if emitted.insert(phrase.clone()) {
                    out.push_str(&phrase);
                }
            }
        }
    }
    out
}

/// Append only missing meanings. Deduplication spans the query, authorization does not.
pub fn normalize_ncx_query(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    let clauses = terms(&lower);
    let mut additions = Vec::new();
    let mut add = |meaning| {
        if !additions.contains(&meaning) && !clauses.iter().any(|c| contains_phrase(c, meaning)) {
            additions.push(meaning);
        }
    };
    for words in &clauses {
        if has_oos_veto(words) {
            continue;
        }
        let ops = operational(words);
        let pair = has_config_backup_phrase(words);
        let shorthand = clauses.len() == 1 && words.len() == 2 && pair;
        let ticket = contains_phrase(words, "tiket perubahan");
        let backup = pair
            || (ticket
                && words.iter().copied().any(is_config_term)
                && words.iter().copied().any(is_backup_term));

        for &(key, meaning) in TYPO.iter().chain(OPS) {
            if is_backup_term(key) && !backup {
                continue;
            }
            if words.iter().enumerate().any(|(i, &word)| {
                word == key
                    && !(key == "mo" && words.get(i + 1) == Some(&"ncx"))
                    && (ops || shorthand || anchored(words, i))
            }) {
                add(meaning);
            }
        }
        if ops && backup && words.contains(&"perubahan") {
            add(CHANGE_BACKUP);
        }
        if ops && ticket {
            add("catatan eksekusi");
        }
    }
    if additions.is_empty() {
        raw.to_owned()
    } else {
        format!("{raw} {}", additions.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::normalize_ncx_query;

    #[test]
    fn session_phrase_preserves_original_and_does_not_expand_twice() {
        let raw = "jika buat qoute new install ?";
        let phrase = super::append_ncx_typo_phrases(raw);
        assert_eq!(phrase, "jika buat qoute new install ? quote new install");
        assert_eq!(normalize_ncx_query(&phrase), phrase);
        for raw in ["EBIS: SBL-QOUTE-1 v2", "EBIS qoute v2", "cuti qoute AO"] {
            assert_eq!(super::append_ncx_typo_phrases(raw), raw);
        }
    }

    #[test]
    fn evidence_is_local_to_the_clause_and_the_target() {
        for boundary in ["\n", ";", "?", "!", ". ", ".\n"] {
            for (left, right) in [
                ("EBIS cek", "SN"),
                ("WMS", "provisioning SN"),
                ("qoute new", "install"),
                ("SBL-BPR-00162", "agrement order"),
                ("NCX tiket", "perubahan"),
                ("NCX konfig", "cadangan"),
            ] {
                let raw = format!("{left}{boundary}{right}");
                assert_eq!(super::append_ncx_typo_phrases(&raw), raw);
                assert_eq!(normalize_ncx_query(&raw), raw);
            }
        }
        for raw in [
            "Cloud server provisioning workflow SN",
            "atribut SSID Venue",
            "OSM Bima SN",
            "NCX Mo Sn",
            "NCX atribut Sn",
            "NCX qoute Sn",
            "WMS provisioning unrelated Sn",
            "EAI SCONE unrelated Sn",
            "quote new install for tin (Sn)",
            "NCX backup server untuk konfigurasi sebelum perubahan",
            "EBIS cek SN recipe",
        ] {
            assert_eq!(normalize_ncx_query(raw), raw);
            assert_eq!(super::append_ncx_typo_phrases(raw), raw);
        }
    }

    #[test]
    fn only_the_authorized_clause_contributes_expansions() {
        for (raw, suffix) in [
            ("EBIS cek SN. AO", "serial number"),
            ("WMS provisioning konfig; SN", "konfigurasi"),
            ("NCX modif agrement", "agreement modify"),
            ("quoute new instal", "quote install"),
            ("ORA-1234 MO NCX SN", "serial number"),
            (
                "NCX tiket perubahan backup server untuk konfigurasi",
                "cadangan arsip konfigurasi layanan terdampak untuk rollback catatan eksekusi",
            ),
        ] {
            let once = normalize_ncx_query(raw);
            assert_eq!(once, format!("{raw} {suffix}"));
            assert_eq!(normalize_ncx_query(&once), once);
        }
    }

    #[test]
    fn identifiers_are_not_product_labels() {
        for token in [
            "epub/ncx",
            "ncx/toc.xml",
            "/books/ncx/chapter1.xhtml",
            "https://example.com/ncx/docs",
            "ncx:chapter1",
            "https://github.com/org/ebis/issues/12",
            ".ncx",
            "toc.ncx",
        ] {
            let raw = format!("({token}) cek SN");
            assert_eq!(normalize_ncx_query(&raw), raw);
        }
        for raw in [
            "NCX: cek SN",
            "EBIS cek SN",
            "SCONE EAI SN",
            "WMS SSID SN",
            "SSID WMS SN",
        ] {
            assert_eq!(normalize_ncx_query(raw), format!("{raw} serial number"));
        }
    }

    #[test]
    fn empty_and_whitespace_inputs_are_unchanged() {
        assert_eq!(normalize_ncx_query(""), "");
        assert_eq!(normalize_ncx_query("   "), "   ");
    }

    #[test]
    fn oos_veto_blocks_expansion_without_matching_execution_substring() {
        assert_eq!(normalize_ncx_query("cuti AO"), "cuti AO");
        assert_eq!(
            normalize_ncx_query("NCX: resep baso dan cadangan"),
            "NCX: resep baso dan cadangan"
        );
        let valid = "Workflow execution failed on qoute AO SBL-BPR-00162";
        let normalized = normalize_ncx_query(valid);
        assert_eq!(
            normalized,
            "Workflow execution failed on qoute AO SBL-BPR-00162 quote activation order"
        );
        assert_eq!(normalize_ncx_query(&normalized), normalized);
    }

    #[test]
    fn preserves_error_codes_versions_and_mo_ncx_phrase() {
        assert_eq!(
            normalize_ncx_query("ORA-01017 SBL-DO-0001 v2 V17"),
            "ORA-01017 SBL-DO-0001 v2 V17"
        );
        assert_eq!(
            normalize_ncx_query("prosedur handover note shift MO NCX"),
            "prosedur handover note shift MO NCX"
        );
    }

    #[test]
    fn change_control_terms_are_independent_contextual_and_idempotent() {
        for (raw, suffix) in [
            ("NCX TIKET PERUBAHAN v2", "catatan eksekusi"),
            (
                "WIBS backup konfig sebelum perubahan",
                "konfigurasi cadangan arsip konfigurasi layanan terdampak untuk rollback",
            ),
            ("konfig cadangan", "konfigurasi backup"),
            ("EBIS cadangan konfigurasi", "backup"),
        ] {
            let once = normalize_ncx_query(raw);
            assert_eq!(once, format!("{raw} {suffix}"));
            assert_eq!(normalize_ncx_query(&once), once);
        }
        for raw in [
            "tiket perubahan jadwal",
            "NCX tiket perubahan cuti cadangan konfigurasi",
            "WIBS perubahan sambungan cadangan",
            "EBIS tiket perubahan catatan eksekusi",
            "ORA-01017 SBL-BPR-00162 TNS-12541 OSB-380000 v2 tiket biasa",
        ] {
            assert_eq!(normalize_ncx_query(raw), raw);
        }
    }

    #[test]
    fn backup_shorthand_and_common_words_do_not_supply_incident_evidence() {
        for raw in [
            "What is the retail price of a tin (Sn) scone tray?",
            "Bagaimana membuat cadangan konfigurasi layer WMS di QGIS sebelum perubahan peta?",
            "How do I add an EPUB .ncx entry for the chapter on tin (Sn)?",
            "How do I modify agreement terms for my apartment in St Louis, MO?",
            "What is the retail price of a scone and tin (Sn) baking tray?",
            "I want to buy a scone at a retail bakery, is Sn metal safe?",
            "OpenStreetMap (OSM) retail store workflow: check Sn label",
            "Bagaimana membuat cadangan konfigurasi router Wi-Fi gudang WMS sebelum perubahan SSID?",
            "Bagaimana membuat cadangan konfigurasi server OSM sebelum perubahan jadwal?",
            "How do I backup a scone recipe website konfigurasi sebelum perubahan?",
            "retail scone SN",
            "wms konfigurasi SN",
            "ssid retail SN",
            "osm workflow SN",
            "ncx-config SN",
            "toc.ncx SN",
            "How do I create SSID on my home router for tin (Sn)?",
            "EBIS retail SN",
            "EBIS scone SN",
            "How do I check ncx for tin (Sn)?",
            "Is tin (Sn) safe for a scone baking tray?",
            "cara ganti SSID wifi rumah",
            "Bagaimana membuat cadangan konfigurasi router Wi-Fi rumah sebelum perubahan SSID?",
            "What is the retail price of tin (Sn)?",
            "Bagaimana membuat cadangan konfigurasi laptop pribadi sebelum perubahan OS?",
            "cadangan konfigurasi sebelum perubahan",
            "backup konfig perubahan",
            "konfigurasi cadangan SN",
            "retail qoute order SN",
            "workflow provisioning quote agreement SN",
            "ORA-v2 SBL-v17 TNS-price OSB-book SN",
            "EAI timeout SN",
            "OSM hiking map SN",
            "WMS box SN",
            "SCONE baking SN",
            "ncx",
            "siebel",
            "ebis",
            "wibs",
            "eai",
            "scone",
            "osm",
            "wms",
            "ssid",
        ] {
            assert_eq!(normalize_ncx_query(raw), raw, "{raw}");
            assert_eq!(super::append_ncx_typo_phrases(raw), raw, "{raw}");
        }
        for (raw, expected) in [
            ("EBIS cek SSID SN", "EBIS cek SSID SN serial number"),
            ("WMS provisioning SN", "WMS provisioning SN serial number"),
            ("EAI SCONE SN", "EAI SCONE SN serial number"),
            (
                "WMS provisioning konfig",
                "WMS provisioning konfig konfigurasi",
            ),
        ] {
            assert_eq!(normalize_ncx_query(raw), expected, "{raw}");
            assert_eq!(normalize_ncx_query(expected), expected, "{expected}");
        }
        for code in ["ORA-01017", "SBL-BPR-00162", "TNS-12541", "OSB-380000"] {
            let raw = format!("{code} v2 SN");
            assert_eq!(normalize_ncx_query(&raw), format!("{raw} serial number"));
        }
    }

    #[test]
    fn additive_expansion_is_contextual_and_idempotent() {
        for raw in [
            "konfig cadangan",
            "EBIS backup konfigurasi",
            "NCX AO AO activation order",
        ] {
            let once = normalize_ncx_query(raw);
            assert_eq!(normalize_ncx_query(&once), once);
        }
        let query = "Validasi atribut SSID Venue WMS";
        let normalized = normalize_ncx_query(query);
        assert_eq!(normalized, "Validasi atribut SSID Venue WMS attribute");
        assert_eq!(normalize_ncx_query(&normalized), normalized);
        assert_eq!(
            normalize_ncx_query("How do I reset the portal password?"),
            "How do I reset the portal password?"
        );
    }
}
