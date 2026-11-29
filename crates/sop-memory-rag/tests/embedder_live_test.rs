use sop_memory_rag::{
    cosine_similarity, DenseEmbedder, LocalBgem3Config, LocalBgem3Embedder, DEFAULT_BGE_M3_DIM,
};
use std::path::PathBuf;

#[tokio::test]
async fn local_bgem3_embedder_produces_1024_dims_handles_4800_chars_and_batch_stability() {
    let Ok(dir_str) = std::env::var("SOP_BGE_M3_DIR") else {
        return;
    };
    if dir_str.trim().is_empty() {
        return;
    }
    let dir = PathBuf::from(dir_str);
    let cfg = LocalBgem3Config::new(dir.join("model_quantized.onnx"), dir);
    let emb = LocalBgem3Embedder::try_new(cfg).expect("load local bge-m3");
    assert_eq!(emb.dimension(), DEFAULT_BGE_M3_DIM);
    assert_eq!(emb.max_length(), 1024);

    let short = "Error ORA-01017 invalid username password logon denied Oracle 12c".to_string();
    let short_peer =
        "Error ORA-12154 TNS could not resolve connect identifier Oracle 12c".to_string();
    let long = "srvrmgr /g gw /e ent /s srv -c \"restart comp WfProcMgr\" ORA-01017 S_ORDER_X\n"
        .repeat(70);
    assert!(long.len() >= 4800);

    // 1. Repeated identical call must be bit-for-bit / >= 0.9999 deterministic
    let v_single = emb
        .embed(std::slice::from_ref(&short))
        .await
        .expect("single 1");
    let v_single_2 = emb
        .embed(std::slice::from_ref(&short))
        .await
        .expect("single 2");
    assert_eq!(v_single.len(), 1);
    assert_eq!(v_single[0].len(), DEFAULT_BGE_M3_DIM);
    let cos_repeat = cosine_similarity(&v_single[0], &v_single_2[0]);
    assert!(
        cos_repeat >= 0.9999,
        "repeated identical embed must be deterministic, got {cos_repeat:.6}"
    );

    // 2. Dynamic INT8 batch with different peer stays within expected >= 0.98 cosine envelope
    let v_same_len_batch = emb
        .embed(&[short.clone(), short_peer])
        .await
        .expect("same-length batch");
    let cos_batch = cosine_similarity(&v_single[0], &v_same_len_batch[0]);
    assert!(
        cos_batch >= 0.98,
        "INT8 cross-batch cosine drift too large: {cos_batch:.6}"
    );

    // 3. Standalone 4800-char atomic chunk (batch=1, as enforced by QdrantSopStore for >1500 chars)
    let v_long = emb.embed(&[long]).await.expect("long chunk");
    assert_eq!(v_long.len(), 1);
    assert_eq!(v_long[0].len(), DEFAULT_BGE_M3_DIM);
    assert!(v_long[0].iter().all(|x| x.is_finite()));
}
