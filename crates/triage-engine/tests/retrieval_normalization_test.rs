#[path = "../../sop-memory-rag/tests/support/controlled_bm25.rs"]
mod controlled_bm25;

use controlled_bm25::{controlled_point, ControlledBm25Transport};
use sop_memory_rag::{normalize_ncx_query, normalizer::append_ncx_typo_phrases};
use sop_memory_rag::{
    DenseEmbedder, HybridRetriever, MatchStatus, NoopReranker, SearchRequest, SopMemoryConfig,
    SopMemoryError, SopRetriever,
};
use std::sync::Arc;

#[test]
fn nonconsecutive_typo_phrases_are_emitted_once_in_first_seen_order() {
    let raw = "NCX qoute new install agrement order qoute new install";
    let expanded = append_ncx_typo_phrases(raw);
    assert_eq!(expanded, format!("{raw} quote new install agreement order"));
    assert_eq!(append_ncx_typo_phrases(&expanded), expanded);
}

#[test]
fn f7_ncx_typo_normalization_expands_ops_terms_preserves_error_codes_and_blocks_oos_drift() {
    let codes = "ORA-01017 SBL-COM-00036 TNS-12541 OSB-380000 v2 V17 (SBL-QOUTE-1)";
    let query = format!("NCX: Qoute, aggrement sertipikat konfig suspnd resum validas {codes}");
    let result = normalize_ncx_query(&query);
    assert_eq!(
        result,
        format!("{query} quote agreement sertifikat konfigurasi suspend resume validasi")
    );

    // Indonesian "atribut" is preserved intact while "attribute" is appended additively.
    let attr_query = "Validasi atribut SSID Venue WMS";
    let attr_norm = normalize_ncx_query(attr_query);
    assert_eq!(attr_norm, "Validasi atribut SSID Venue WMS attribute");
    assert_eq!(normalize_ncx_query(&attr_norm), attr_norm);

    // Substring "cuti" inside "execution" must not suppress typo cleanup or ops expansion.
    let exec_query = "Workflow execution failed on qoute AO SBL-BPR-00162";
    assert_eq!(
        normalize_ncx_query(exec_query),
        "Workflow execution failed on qoute AO SBL-BPR-00162 quote activation order"
    );

    // Contextual expansion for safe NCX ops keys (idempotent).
    for (term, meaning) in [
        ("AO", "activation order"),
        ("MO", "modify order"),
        ("OLI", "order line item"),
        ("SN", "serial number"),
        ("BASO", "berita acara siap operasi"),
        ("cadangan konfigurasi", "backup"),
        ("backup konfigurasi", "cadangan"),
    ] {
        let input = format!("NCX {term} {codes}");
        let normalized = normalize_ncx_query(&input);
        assert!(
            normalized.starts_with(&input) && normalized.contains(meaning),
            "{normalized}"
        );
        assert_eq!(normalize_ncx_query(&normalized), normalized);
    }

    // Unsafe short keys (do/so/ro), MO NCX, hyphenated error codes, and bare short keys
    // without ops context must remain byte-identical.
    for unchanged in [
        "General chemistry: is Sn a metal?",
        "ao mo do so ro sn",
        "agreement SN",
        "general quote SN",
        "general qoute SN",
        "I have a ticket for a flight so do I need SN?",
        "ganti oli mobil untuk perjalanan umum",
        "tiket konser dan oli cadangan",
        "order baso di kantin",
        "WIBS rollback workflow dari cadangan",
        "WIBS pemeriksaan sambungan cadangan",
        "SBL-AO-0001 ORA-QOUTE-1 TNS-BASO-1 OSB-OLI-1 V17",
        "EBIS: cuti qoute AO",
        "What do I check for ORA-01017?",
        "Error ORA-01017 so logon fails",
        "prosedur handover note shift MO NCX",
        "SBL-DO-0001 error pada tiket",
        "How do I book a flight?",
        "Why is it so hot today?",
        "How do I reset the portal password?",
        "so the ticket is lost",
        "beli baso di kantin kantor",
        "ganti oli mobil di bengkel",
        "ao",
        "mo",
        "do",
        "so",
        "ro",
        "sn",
        "cuti AO",
        "slip gaji MO",
        "parkir cadangan",
        "resep baso",
        "cuaca SO",
        "how do I apply for leave?",
        "oli mesin motor",
        "NCX: resep baso dan cadangan",
    ] {
        assert_eq!(normalize_ncx_query(unchanged), unchanged, "{unchanged}");
    }
}

#[tokio::test]
async fn ambiguous_retail_and_backup_queries_abstain_through_both_normalization_stages() {
    // Only an injected synonym can align with the candidate vector [1, 0].
    struct SynonymEmbedder;

    #[async_trait::async_trait]
    impl DenseEmbedder for SynonymEmbedder {
        fn dimension(&self) -> usize {
            2
        }
        fn max_length(&self) -> usize {
            1024
        }
        async fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, SopMemoryError> {
            Ok(texts
                .iter()
                .map(|text| {
                    if text.contains("serial number") || text.contains("backup") {
                        vec![1.0, 0.0]
                    } else {
                        vec![0.0, 1.0]
                    }
                })
                .collect())
        }
    }

    let mut hit = controlled_point("ops", 1, "c0", 0.0, 1.0);
    hit.payload.content = "serial number backup arsip".to_owned();
    hit.payload.lexical_text.clone_from(&hit.payload.content);
    let retriever = HybridRetriever::new(
        SopMemoryConfig::default(),
        Arc::new(ControlledBm25Transport { hits: vec![hit] }),
        Arc::new(SynonymEmbedder),
        Arc::new(NoopReranker),
    )
    .unwrap();
    for raw in [
        "EBIS cek SN recipe",
        "How do I map LDAP sn to last name in our school account provisioning workflow?",
        "Bagaimana membuat cadangan konfigurasi router rumah untuk SSID Venue sebelum perubahan sandi?",
        "Bagaimana membuat cadangan konfigurasi router rumah sebelum perubahan SSID? WMS di QGIS itu apa?",
        "Bagaimana membuat cadangan konfigurasi router rumah sebelum perubahan SSID?\nWMS di QGIS itu apa?",
        "Bagaimana membuat cadangan konfigurasi router rumah sebelum perubahan SSID\nWMS di QGIS itu apa?",
        "Bagaimana membuat cadangan konfigurasi QGIS sebelum perubahan peta OSM Bima?",
        "How do I list molybdenum (Mo) and tin (Sn) in the NCX file of my chemistry EPUB?",
        "Apakah file NCX perlu atribut untuk bab tentang timah (Sn) di EPUB?",
        "What is the retail price of tin (Sn) on an EPUB NCX page with a qoute from a book?",
        "How do I map LDAP sn to last name in our school account provisioning process?",
        "Bagaimana membuat cadangan konfigurasi router rumah sebelum perubahan SSID? Apakah WMS tersedia di QGIS?",
        "How do I list tin (Sn) in the NCX file of my chemistry EPUB?",
        "How do I list Mo and Sn in toc.ncx or .ncx or ncx-index?",
        "What is the retail price of a scone tray made of tin (Sn) in St Louis, MO?",
        "Can I tag tin (Sn) on an OSM retail map imported via WMS and EAI?",
        "NCX atribut",
        "NCX qoute",
        "NCX Mo",
        "MO NCX AO SN",
        "EBIS konfig SN",
        "EBIS agrement SN",
        "How does Terraform provisioning workflow handle a tin (Sn) asset tag?",
        "Azure AD provisioning workflow: bagaimana membuat cadangan konfigurasi sebelum perubahan?",
        "Cloud server provisioning workflow SN",
        "Edit /books/ncx/chapter1.xhtml for tin (Sn) check AO",
        "See https://example.com/ncx/docs for tin (Sn) AO",
        "Check file epub/ncx file for Sn in St Louis MO",
        "EPUB ncx:chapter1 for tin (Sn) MO",
        "https://github.com/org/ebis/issues/12 AO SN",
        "Hotel guest SSID venue Wi-Fi: bagaimana membuat cadangan konfigurasi sebelum perubahan?",
        "WMS provisioning untuk sekolah dengan tin (Sn)",
        "epub/ncx cek SN",
        "ncx/toc.xml cek SN",
        "/books/ncx/chapter1.xhtml cek SN",
        "https://example.com/ncx/docs cek SN",
        "ncx:chapter1 cek SN",
        "https://github.com/org/ebis/issues/12 cek SN",
        "EBIS cek? SN",
        "EBIS cek! SN",
        "EBIS cek; SN",
        "EBIS cek\nSN",
        "EBIS cek. SN",
        "What is the retail price of a tin (Sn) scone tray?",
        "Bagaimana membuat cadangan konfigurasi layer WMS di QGIS sebelum perubahan peta?",
        "How do I add an EPUB .ncx entry for the chapter on tin (Sn)?",
        "How do I modify agreement terms for my apartment in St Louis, MO?",
        "What is the retail price of a scone and tin (Sn) baking tray?",
        "I want to buy a scone at a retail bakery, is Sn metal safe?",
        "OpenStreetMap (OSM) retail store workflow: check Sn label",
        "Bagaimana membuat cadangan konfigurasi router Wi-Fi gudang WMS sebelum perubahan SSID?",
        "Bagaimana membuat cadangan konfigurasi server OSM sebelum perubahan jadwal?",
        "Bagaimana membuat cadangan konfigurasi situs recipe scone sebelum perubahan?",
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
        "Bagaimana membuat cadangan konfigurasi router Wi-Fi rumah sebelum perubahan SSID?",
        "What is the retail price of tin (Sn)?",
        "Bagaimana membuat cadangan konfigurasi laptop pribadi sebelum perubahan OS?",
    ] {
        let session = append_ncx_typo_phrases(raw);
        let normalized = normalize_ncx_query(&session);
        let result = retriever
            .search(SearchRequest::new(&session, "user_kantor"))
            .await
            .unwrap();
        assert_eq!(session.as_bytes(), raw.as_bytes());
        assert_eq!(normalized.as_bytes(), raw.as_bytes(), "{normalized}");
        assert_eq!(result.status, MatchStatus::NoSopMatch, "{raw}");
        assert!(result.hits.is_empty());
    }
    // AGY C5-M01 raw-token control: verify byte-equal non-expansion only
    // (`SynonymEmbedder` triggers on raw substring "backup" even with no expansion).
    let recipe_backup = "How do I backup a scone recipe website konfigurasi sebelum perubahan?";
    let recipe_session = append_ncx_typo_phrases(recipe_backup);
    assert_eq!(recipe_session.as_bytes(), recipe_backup.as_bytes());
    assert_eq!(
        normalize_ncx_query(&recipe_session).as_bytes(),
        recipe_backup.as_bytes()
    );
    // Literal fixture terms can score before normalization. Check exact bytes here.
    for raw in [
        "How do I backup my EPUB ncx/toc.xml konfigurasi sebelum perubahan?",
        "NCX backup server untuk konfigurasi sebelum perubahan",
        "Can I get a quote new install for a tin (Sn) roof?",
    ] {
        let session = append_ncx_typo_phrases(raw);
        assert_eq!(session, raw);
        assert_eq!(normalize_ncx_query(&session), raw);
    }
    assert_eq!(
        normalize_ncx_query(&append_ncx_typo_phrases("EBIS cek SN")),
        "EBIS cek SN serial number"
    );
    for raw in [
        "EBIS cek SN",
        "WIBS cadangan konfigurasi",
        "EBIS cek SSID SN",
        "WMS provisioning SN",
    ] {
        let result = retriever
            .search(SearchRequest::new(raw, "user_kantor"))
            .await
            .unwrap();
        assert_eq!(result.status, MatchStatus::Matched, "{raw}");
        assert_eq!(result.hits.len(), 1);
        assert_eq!(result.hits[0].doc_id, "ops");
    }
}
