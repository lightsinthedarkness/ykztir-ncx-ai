use chrono::{Duration, Utc};
use qdrant_client::Qdrant;
use sop_core::{IngestResult, SopChunk, SopMetadata, SopSegment, SourceType};
use sop_memory_rag::{
    DenseEmbedder, HybridRetriever, LocalBgem3Config, LocalBgem3Embedder, MatchStatus,
    NoopReranker, QdrantGrpcTransport, QdrantSopStore, SearchRequest, SopMemoryConfig,
    SopMemoryErrorCode, SopRetriever, SopVectorStore, UpsertOptions,
};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use uuid::Uuid;

struct CollectionCleanup {
    url: String,
    collection: String,
    cleaned: bool,
}

impl CollectionCleanup {
    async fn delete_now(&mut self) {
        if self.cleaned {
            return;
        }
        self.cleaned = true;
        if let Ok(client) = Qdrant::from_url(&self.url)
            .timeout(std::time::Duration::from_secs(5))
            .build()
        {
            let _ = client.delete_collection(&self.collection).await;
        }
    }
}

impl Drop for CollectionCleanup {
    fn drop(&mut self) {
        if self.cleaned {
            return;
        }
        let url = self.url.clone();
        let col = self.collection.clone();
        let _ = std::thread::spawn(move || {
            if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                rt.block_on(async {
                    if let Ok(client) = Qdrant::from_url(&url)
                        .timeout(std::time::Duration::from_secs(5))
                        .build()
                    {
                        let _ = client.delete_collection(&col).await;
                    }
                });
            }
        })
        .join();
    }
}

fn live_env() -> Option<(String, PathBuf)> {
    let url = std::env::var("QDRANT_TEST_URL").ok()?;
    let model_dir = std::env::var("SOP_BGE_M3_DIR").ok()?;
    if url.trim().is_empty() || model_dir.trim().is_empty() {
        return None;
    }
    Some((url, PathBuf::from(model_dir)))
}

fn build_ingest(
    doc_id: &str,
    ver: u32,
    seg: SopSegment,
    roles: &[&str],
    chunks_spec: &[(&str, &str)],
) -> IngestResult {
    let now = Utc::now();
    let nz = NonZeroU32::new(ver).expect("nz");
    let chunks = chunks_spec
        .iter()
        .enumerate()
        .map(|(i, (heading, body))| SopChunk {
            chunk_id: format!("{doc_id}:v{ver}:{i}"),
            chunk_index: i,
            doc_id: doc_id.to_string(),
            source_filename: format!("{doc_id}.docx"),
            source_file_sha256: "livehash".to_string(),
            segment: seg,
            source_type: SourceType::Sop,
            doc_version: nz,
            is_active: true,
            valid_from: now,
            valid_until: None,
            role_acl: roles.iter().map(|s| (*s).to_string()).collect(),
            section_path: vec![(*heading).to_string()],
            section_heading: (*heading).to_string(),
            content: (*body).to_string(),
            has_code_or_cli: true,
            oversized_atomic_split: false,
            asset_ids: vec![],
            asset_captions: vec![],
            content_sha256: sop_core::sha256_text(body),
            source_span: None,
        })
        .collect();
    IngestResult {
        metadata: SopMetadata {
            doc_id: doc_id.to_string(),
            source_filename: format!("{doc_id}.docx"),
            source_file_sha256: "livehash".to_string(),
            segment: seg,
            source_type: SourceType::Sop,
            doc_version: nz,
            is_active: true,
            valid_from: now,
            valid_until: None,
            role_acl: roles.iter().map(|s| (*s).to_string()).collect(),
        },
        chunks,
        assets: vec![],
    }
}

#[tokio::test]
async fn live_qdrant_1_20_hybrid_versioning_acl_ood_and_recall() {
    let Some((url, model_dir)) = live_env() else {
        // Offline CI/dev mode without live Qdrant or local weights: covered by offline FakeTransport suite.
        return;
    };

    let collection = format!("test_sop_{}", Uuid::new_v4().simple());
    let mut cleanup = CollectionCleanup {
        url: url.clone(),
        collection: collection.clone(),
        cleaned: false,
    };

    let cfg = SopMemoryConfig {
        qdrant_url: url.clone(),
        collection: collection.clone(),
        ..SopMemoryConfig::default()
    };
    let transport = Arc::new(QdrantGrpcTransport::connect(&cfg).expect("connect qdrant"));
    let embedder: Arc<LocalBgem3Embedder> = Arc::new(
        LocalBgem3Embedder::try_new(LocalBgem3Config::new(
            model_dir.join("model_quantized.onnx"),
            model_dir.clone(),
        ))
        .expect("load local bge-m3"),
    );
    let store =
        QdrantSopStore::new(cfg.clone(), transport.clone(), embedder.clone()).expect("store");
    let retriever = HybridRetriever::new(
        cfg.clone(),
        transport.clone(),
        embedder.clone(),
        Arc::new(NoopReranker),
    )
    .expect("retriever");

    // 1. Idempotent ensure_collection + health_check
    store.ensure_collection().await.expect("ensure 1");
    store
        .ensure_collection()
        .await
        .expect("ensure 2 idempotent");
    store.health_check().await.expect("health ok");

    // 2. Index realistic NCX corpus (incl. near-collisions, negations, ACL-restricted admin doc)
    let docs = [
            (
                "doc_ora01017",
                SopSegment::Ebis,
                &["user_kantor", "admin_sop"][..],
                "Troubleshooting Login Oracle",
                "Error ORA-01017: invalid username/password; logon denied saat Siebel Server tidak bisa login ke Oracle 12c. Periksa tnsnames.ora dan reset password sesuai SOP DBA.",
            ),
            (
                "doc_ora12154",
                SopSegment::Ebis,
                &["user_kantor", "admin_sop"][..],
                "Troubleshooting TNS Oracle",
                "Error ORA-12154: TNS:could not resolve the connect identifier specified. Cek alias di tnsnames.ora dan sqlnet.ora pada server Siebel 16.",
            ),
            (
                "doc_ora12541",
                SopSegment::Ebis,
                &["user_kantor", "admin_sop"][..],
                "Troubleshooting Listener",
                "Error ORA-12541: TNS:no listener. Cek lsnrctl status dan pastikan listener Oracle aktif di port 1521.",
            ),
            (
                "doc_s_order_x",
                SopSegment::Ebis,
                &["user_kantor", "admin_sop"][..],
                "Domain Pack Siebel 16",
                "Tabel S_ORDER_X menyimpan kolom extension order kustom EBIS seperti ATTRIB_03 dan ATTRIB_45.",
            ),
            (
                "doc_s_order",
                SopSegment::Ebis,
                &["user_kantor", "admin_sop"][..],
                "Domain Pack Siebel 16",
                "Tabel S_ORDER adalah tabel utama header order NCX untuk menyimpan ORDER_NUM dan STATUS_CD.",
            ),
            (
                "doc_cx_ncx_ord",
                SopSegment::Wibs,
                &["user_kantor", "admin_sop"][..],
                "Domain Pack WIBS",
                "Tabel kustom CX_NCX_ORD menyimpan staging provisioning order WIBS dengan indeks ROW_ID.",
            ),
            (
                "doc_srvrmgr",
                SopSegment::General,
                &["user_kantor", "admin_sop"][..],
                "SOP Restart Komponen",
                "Restart komponen Workflow Process Manager memakai srvrmgr /g gateway /e enterprise /s server -c \"restart comp WfProcMgr\" lalu pastikan status Running.",
            ),
            (
                "doc_keytool",
                SopSegment::General,
                &["user_kantor", "admin_sop"][..],
                "SOP TLS Tomcat",
                "Import sertifikat SSL ke keystore Tomcat: keytool -importcert -alias ncxgw -file /opt/Siebel16/certs/gw.crt -keystore /opt/Siebel16/certs/keystore.jks.",
            ),
            (
                "doc_sbl_eai",
                SopSegment::Ebis,
                &["user_kantor", "admin_sop"][..],
                "SOP EAI Integration",
                "Error SBL-EAI-04307 HTTP inbound gagal ke endpoint NCX. Periksa EAI HTTP Transport dan log EAIObjMgr.",
            ),
            (
                "doc_login_gagal",
                SopSegment::Retail,
                &["user_kantor", "admin_sop"][..],
                "SOP Akses Portal",
                "Jika user tidak bisa login ke Siebel Web Client atau status akun belum aktif, periksa komponen SCCObjMgr dan LDAP bind di eapps.cfg.",
            ),
            (
                "doc_chmod",
                SopSegment::General,
                &["user_kantor", "admin_sop"][..],
                "SOP Permission Script",
                "Atur permission skrip backup: chmod 750 /opt/Siebel16/scripts/backup.sh dan chown siebel:siebel.",
            ),
            (
                "doc_admin_only",
                SopSegment::General,
                &["admin_sop"][..],
                "SOP Khusus Admin Audit",
                "Prosedur rahasia rotasi master audit key HSM internal khusus Admin SOP.",
            ),
        ];

    for (id, seg, roles, heading, body) in docs {
        let ing = build_ingest(id, 1, seg, roles, &[(heading, body)]);
        store
            .upsert_ingest_result(&ing, UpsertOptions::default())
            .await
            .expect("upsert live");
    }

    // 3. All-stopword query returns cleanly with NoSopMatch (no gRPC error!)
    let sw = retriever
        .search(SearchRequest::new(
            "bagaimana cara ini dan itu untuk yang di",
            "user_kantor",
        ))
        .await
        .expect("all-stopword ok");
    assert_eq!(sw.status, MatchStatus::NoSopMatch);

    // 4. 10 OOD Indonesian + chmod + /etc/hosts -> NoSopMatch
    let ood = [
        "bagaimana cara memasak nasi goreng di rumah untuk keluarga yang enak",
        "jadwal cuti tahunan karyawan dan pengajuan izin sakit",
        "cara ganti ban mobil yang bocor di jalan tol",
        "resep kopi susu gula aren kekinian untuk jualan",
        "harga tiket kereta cepat jakarta bandung hari ini",
        "cara daftar BPJS kesehatan secara online lewat aplikasi",
        "tips merawat tanaman hias indoor agar daun mengkilap",
        "skor pertandingan sepak bola liga inggris semalam",
        "bagaimana cara belajar bahasa jepang untuk pemula",
        "cara chmod file musik di laptop pribadi saya",
        "edit /etc/hosts untuk blokir iklan game online rumah tangga",
    ];
    for q in ood {
        let r = retriever
            .search(SearchRequest::new(q, "user_kantor"))
            .await
            .expect("ood search");
        assert_eq!(
            r.status,
            MatchStatus::NoSopMatch,
            "OOD query '{q}' falsely matched: {:?}",
            r.hits.first().map(|h| (&h.doc_id, h.score))
        );
    }

    // 5. Near-collision precision, negation, live Recall@5 >= 90%, & p95 latency <= 800 ms
    let in_domain = [
        ("ora-01017", "doc_ora01017"),
        ("ORA-01017 invalid username password", "doc_ora01017"),
        ("error ORA-12154 tnsnames", "doc_ora12154"),
        ("ORA-12541 lsnrctl port 1521", "doc_ora12541"),
        ("tabel s_order_x kolom ATTRIB", "doc_s_order_x"),
        ("tabel S_ORDER header ORDER_NUM", "doc_s_order"),
        ("tabel CX_NCX_ORD provisioning WIBS", "doc_cx_ncx_ord"),
        ("restart WfProcMgr srvrmgr", "doc_srvrmgr"),
        ("import sertifikat TLS keystore keytool", "doc_keytool"),
        ("SBL-EAI-04307 inbound http gagal", "doc_sbl_eai"),
        (
            "tidak bisa login ke siebel web client status belum aktif",
            "doc_login_gagal",
        ),
    ];
    let mut hits_at_5 = 0usize;
    let mut latencies_ms = Vec::with_capacity(in_domain.len());
    for (q, expected) in in_domain {
        let t0 = Instant::now();
        let r = retriever
            .search(SearchRequest::new(q, "user_kantor"))
            .await
            .expect("in-domain search");
        latencies_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(r.status, MatchStatus::Matched, "expected match for '{q}'");
        if q == "ora-01017" || q == "tabel s_order_x kolom ATTRIB" {
            assert_eq!(
                r.hits[0].doc_id, expected,
                "near-collision query '{q}' must rank '{expected}' #1, got '{}'",
                r.hits[0].doc_id
            );
        }
        if r.hits.iter().take(5).any(|h| h.doc_id == expected) {
            hits_at_5 += 1;
        }
    }
    let recall = hits_at_5 as f64 / in_domain.len() as f64;
    assert!(recall >= 0.90, "live Recall@5 = {recall:.2} < 0.90");
    latencies_ms.sort_by(|a, b| a.total_cmp(b));
    let p95 = latencies_ms[((latencies_ms.len() as f64 * 0.95).ceil() as usize)
        .saturating_sub(1)
        .min(latencies_ms.len() - 1)];
    assert!(p95 <= 800.0, "live 3-leg hybrid p95 {p95:.1} ms > 800 ms");

    // 6. role_acl isolation: user_kantor CANNOT retrieve doc_admin_only, admin_sop CAN
    let u_admin = retriever
        .search(SearchRequest::new(
            "rotasi master audit key HSM internal",
            "user_kantor",
        ))
        .await
        .expect("user search");
    assert!(u_admin.hits.iter().all(|h| h.doc_id != "doc_admin_only"));
    let a_admin = retriever
        .search(SearchRequest::new(
            "rotasi master audit key HSM internal",
            "admin_sop",
        ))
        .await
        .expect("admin search");
    assert_eq!(a_admin.status, MatchStatus::Matched);
    assert_eq!(a_admin.hits[0].doc_id, "doc_admin_only");

    // 7. v1 -> v2 zero expired SOP leakage + archive_document
    let v2 = build_ingest(
            "doc_ora01017",
            2,
            SopSegment::Ebis,
            &["user_kantor", "admin_sop"],
            &[(
                "Troubleshooting Login Oracle v2",
                "Prosedur BARU v2 ORA-01017: verifikasi password policy Oracle 12c dan lakukan reset via DBA ticket.",
            )],
        );
    let rep = store
        .upsert_ingest_result(&v2, UpsertOptions::default())
        .await
        .expect("upsert v2");
    assert_eq!(rep.points_upserted, 1);
    assert_eq!(rep.points_deactivated, 1);
    assert_eq!(
        store.active_version("doc_ora01017").await.expect("ver"),
        NonZeroU32::new(2)
    );
    let after_v2 = retriever
        .search(SearchRequest::new("ORA-01017", "user_kantor"))
        .await
        .expect("after v2");
    assert_eq!(after_v2.status, MatchStatus::Matched);
    assert!(
        after_v2
            .hits
            .iter()
            .any(|h| h.doc_id == "doc_ora01017" && h.doc_version.get() == 2),
        "doc_ora01017 v2 must appear in active results"
    );
    assert!(after_v2
        .hits
        .iter()
        .filter(|h| h.doc_id == "doc_ora01017")
        .all(|h| h.doc_version.get() == 2));

    // 8. find_similar_active_documents grouped by doc_id
    let sims = retriever
        .find_similar_active_documents(
            "admin_sop",
            "Troubleshooting Login Oracle ORA-01017",
            Some(SopSegment::Ebis),
            5,
        )
        .await
        .expect("similar docs");
    assert!(sims
        .iter()
        .any(|s| s.doc_id == "doc_ora01017" && s.segment == SopSegment::Ebis));

    // 9. Archive removes from active search
    let archived = store
        .archive_document("doc_ora01017", Utc::now() + Duration::seconds(1))
        .await
        .expect("archive");
    assert_eq!(archived, 1);
    assert_eq!(
        store.active_version("doc_ora01017").await.expect("ver"),
        None
    );
    let after_arch = retriever
        .search(SearchRequest::new("ORA-01017", "user_kantor"))
        .await
        .expect("after arch");
    assert!(after_arch.hits.iter().all(|h| h.doc_id != "doc_ora01017"));

    // 10. SchemaMismatch detection with wrong embedder dimension
    let bad_emb_cfg = SopMemoryConfig {
        qdrant_url: url.clone(),
        collection: collection.clone(),
        ..SopMemoryConfig::default()
    };
    struct WrongDimEmbedder;
    #[async_trait::async_trait]
    impl DenseEmbedder for WrongDimEmbedder {
        fn dimension(&self) -> usize {
            768
        }
        fn max_length(&self) -> usize {
            1024
        }
        async fn embed(
            &self,
            texts: &[String],
        ) -> Result<Vec<Vec<f32>>, sop_memory_rag::SopMemoryError> {
            Ok(vec![vec![0.0; 768]; texts.len()])
        }
    }
    let bad_store =
        QdrantSopStore::new(bad_emb_cfg, transport, Arc::new(WrongDimEmbedder)).expect("bad store");
    assert_eq!(
        bad_store
            .ensure_collection()
            .await
            .expect_err("dim mismatch")
            .code,
        SopMemoryErrorCode::SchemaMismatch
    );

    cleanup.delete_now().await;
}
