use sop_core::{scrub_secrets, REDACTED_SECRET};

#[test]
fn secret_scrubber_redacts_cli_storepass_keypass_and_double_dash_password() {
    let raw = "keytool -importcert -keystore /opt/ohs/cert.jks -storepass MyS3cr3t! -keypass K3yP@ss --password 'quoted pass' -alias ebis";
    let clean = scrub_secrets(raw);
    assert!(!clean.contains("MyS3cr3t!"));
    assert!(!clean.contains("K3yP@ss"));
    assert!(!clean.contains("quoted pass"));
    assert!(clean.contains(&format!("-storepass {REDACTED_SECRET}")));
    assert!(clean.contains(&format!("-keypass {REDACTED_SECRET}")));
    assert!(clean.contains(&format!("--password {REDACTED_SECRET}")));
    assert!(clean.contains("-keystore /opt/ohs/cert.jks"));
    assert!(clean.contains("-alias ebis"));
}

#[test]
fn secret_scrubber_redacts_kv_passwords_and_shell_exports() {
    let raw = "password=Alpha123\npasswd=Beta456\npwd=Gamma789\nexport DB_PASS=Delta000\nexport API_TOKEN=\"Tok3nVal\"\nexport SIGNING_SECRET=SecVal\nexport APP_KEY=KeyVal123";
    let clean = scrub_secrets(raw);
    for leaked in [
        "Alpha123",
        "Beta456",
        "Gamma789",
        "Delta000",
        "Tok3nVal",
        "SecVal",
        "KeyVal123",
    ] {
        assert!(!clean.contains(leaked), "leaked secret: {leaked}\n{clean}");
    }
    assert!(clean.contains(&format!("password={REDACTED_SECRET}")));
    assert!(clean.contains(&format!("passwd={REDACTED_SECRET}")));
    assert!(clean.contains(&format!("pwd={REDACTED_SECRET}")));
    assert!(clean.contains(&format!("export DB_PASS={REDACTED_SECRET}")));
    assert!(clean.contains(&format!("export API_TOKEN={REDACTED_SECRET}")));
}

#[test]
fn secret_scrubber_redacts_xml_password_elements_and_attributes() {
    let raw = r#"<Connector port="8443" password="XmlAttrSecret"><Password>XmlElemSecret</Password></Connector>"#;
    let clean = scrub_secrets(raw);
    assert!(!clean.contains("XmlAttrSecret"));
    assert!(!clean.contains("XmlElemSecret"));
    assert!(clean.contains(&format!("password=\"{REDACTED_SECRET}\"")));
    assert!(clean.contains(&format!("<Password>{REDACTED_SECRET}</Password>")));
    assert!(clean.contains("port=\"8443\""));
}

#[test]
fn secret_scrubber_redacts_oracle_identified_by_tns_and_jdbc_urls() {
    let raw = "ALTER USER siebel_app IDENTIFIED BY OraclePass99;\nsqlplus siebel_ro/ReadOnly77@NCXPROD\njdbc:oracle:thin:appuser/JdbcPass88@//10.0.0.10:1521/NCXDB";
    let clean = scrub_secrets(raw);
    for leaked in ["OraclePass99", "ReadOnly77", "JdbcPass88"] {
        assert!(
            !clean.contains(leaked),
            "leaked DB secret: {leaked}\n{clean}"
        );
    }
    assert!(clean.contains(&format!("IDENTIFIED BY {REDACTED_SECRET}")));
    assert!(clean.contains(&format!("siebel_ro/{REDACTED_SECRET}@NCXPROD")));
    assert!(clean.contains(&format!(
        "jdbc:oracle:thin:appuser/{REDACTED_SECRET}@//10.0.0.10:1521/NCXDB"
    )));
}

#[test]
fn secret_scrubber_redacts_bearer_tokens_and_pem_private_keys() {
    let raw = "Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.payload.sig\n-----BEGIN RSA PRIVATE KEY-----\nMIIEpAIBAAKCAQEA123456\n-----END RSA PRIVATE KEY-----\ndone";
    let clean = scrub_secrets(raw);
    assert!(!clean.contains("eyJhbGciOiJIUzI1NiJ9"));
    assert!(!clean.contains("MIIEpAIBAAKCAQEA123456"));
    assert!(clean.contains(&format!("Authorization: Bearer {REDACTED_SECRET}")));
    assert!(clean.contains(REDACTED_SECRET));
    assert!(clean.ends_with("done"));
}

#[test]
fn secret_scrubber_preserves_normal_non_secret_cli_and_sql() {
    let benign = "/opt/Siebel16/ohs/bin/opmnctl status\nSELECT ROW_ID, STATUS_CD FROM SIEBEL.S_ORDER WHERE ORDER_NUM = '1-ABC';\nchmod 644 /opt/cert/server.crt\nkeytool -list -keystore /opt/cert/trust.jks\nexport SIEBEL_ROOT=/opt/Siebel16";
    let clean = scrub_secrets(benign);
    assert_eq!(
        clean, benign,
        "Non-secret operational commands must not be mangled by scrubber"
    );
}

#[test]
fn secret_scrubber_handles_angle_brackets_prefixed_keys_equals_flags_and_self_closing_xml() {
    let raw = concat!(
        "keytool -storepass=EqPass1 -keypass Pass<123\n",
        "db_password=<AngleSecret> -Djavax.net.ssl.keyStorePassword=JvmPass9\n",
        "<Config><Password/><Host>ok.internal</Host><ns:Password>NsSec8</ns:Password></Config>\n",
        "https://docs.example.com/user@host/guide"
    );
    let clean = scrub_secrets(raw);
    for leaked in [
        "EqPass1",
        "Pass<123",
        "<123",
        "AngleSecret",
        "JvmPass9",
        "NsSec8",
    ] {
        assert!(
            !clean.contains(leaked),
            "leaked secret '{leaked}':\n{clean}"
        );
    }
    assert!(
        clean.contains("<Password/><Host>ok.internal</Host>"),
        "self-closing <Password/> must not swallow following XML:\n{clean}"
    );
    assert!(
        clean.contains("https://docs.example.com/user@host/guide"),
        "HTTP URL must not be false-matched as Oracle TNS:\n{clean}"
    );
    // Idempotency check
    assert_eq!(scrub_secrets(&clean), clean);
}

#[test]
fn f13_wave2_scrubber_redacts_siebel_srvrmgr_uri_basic_apikey_curl_and_json_yaml() {
    let curl_basic_flag = format!(
        "{} -u admin:{} http://127.0.0.1:8080/healthz\n",
        "curl", "CurlPass44"
    );
    let raw = format!(
        "{}{}{}",
        concat!(
            "srvrmgr /g gw01 /e ENT_PROD /u SADMIN /p SiebelProd99 /c \"list comp\"\n",
            "keytool -importkeystore -srcstorepass SrcPass1 -deststorepass DestPass2\n",
            "postgres://triage:PgSecret77@127.0.0.1:5432/ykztir_triage\n",
            "Authorization: Basic dXNlcjpzZWNyZXQ=\n",
            "X-Api-Key: MyHeaderKey88\n",
        ),
        curl_basic_flag,
        concat!(
            "curl --user \"admin:my secret pass 2\" http://127.0.0.1:8080/readyz\n",
            "  /u SADMIN /p MultilinePass88\n",
            "{\"client_secret\": \"JsonSec55\", \"jwt_secret\": \"JwtSec99\", \"secret\": \"BareSec11\", \"api_key\": \"JsonApi66\", \"token_count\": 42}\n",
            "webhook_secret: HookSec22\n",
            "passphrase: YamlPhrase33\n"
        )
    );
    let clean = scrub_secrets(&raw);
    for leaked in [
        "SiebelProd99",
        "SrcPass1",
        "DestPass2",
        "PgSecret77",
        "dXNlcjpzZWNyZXQ=",
        "MyHeaderKey88",
        "CurlPass44",
        "my secret pass 2",
        "MultilinePass88",
        "JsonSec55",
        "JwtSec99",
        "BareSec11",
        "JsonApi66",
        "HookSec22",
        "YamlPhrase33",
    ] {
        assert!(!clean.contains(leaked), "leaked '{leaked}' in:\n{clean}");
    }
    assert!(clean.contains("srvrmgr /g gw01 /e ENT_PROD /u SADMIN /p <REDACTED_SECRET>"));
    assert!(clean.contains("postgres://triage:<REDACTED_SECRET>@127.0.0.1:5432/ykztir_triage"));
    assert!(clean.contains("\"token_count\": 42"));
    assert_eq!(scrub_secrets(&clean), clean, "scrubber must be idempotent");
}

#[test]
fn f14_scrubber_redacts_equals_delimited_non_password_secrets_without_mangling_benign_keys() {
    let raw = concat!(
        "TRIAGE_JWT_SECRET=SuperJwtSecretValue123456\n",
        "API_KEY=PlainApiKey77\n",
        "api_key=\"QuotedApiKey88\"\n",
        "https://intranet.local/cb?access_token=TokQry99&refresh_token=RefQry11&max_tokens=512\n",
        "<Service client_secret=\"XmlClientSec44\" auth_token='XmlAuthTok55' max_tokens=\"512\"/>\n",
        "private_key=PrivKeyVal33\n",
        "passphrase=PhraseVal66\n",
        "token_count=42\n"
    );
    let clean = scrub_secrets(raw);
    for leaked in [
        "SuperJwtSecretValue123456",
        "PlainApiKey77",
        "QuotedApiKey88",
        "TokQry99",
        "RefQry11",
        "XmlClientSec44",
        "XmlAuthTok55",
        "PrivKeyVal33",
        "PhraseVal66",
    ] {
        assert!(!clean.contains(leaked), "leaked '{leaked}' in:\n{clean}");
    }
    assert!(clean.contains("max_tokens=512"));
    assert!(clean.contains("max_tokens=\"512\""));
    assert!(clean.contains("token_count=42"));
    assert_eq!(scrub_secrets(&clean), clean, "scrubber must be idempotent");
}

#[test]
fn indonesian_pii_scrubber_redacts_nik_phone_email_without_false_positives() {
    let raw = concat!(
        "NIK: 3171012345678901\n",
        "No. KTP=3273019876543210\n",
        "Kontak pelanggan: +6281234567890 / 081298765432 / 6285711223344\n",
        "Email: budi.santoso@pelanggan-synth.id\n",
        "Placeholder: user@example.internal\n",
        "Order ID: 1-2345678901234567\n",
        "SHA prefix: 9876543210123456\n",
    );
    let clean = scrub_secrets(raw);
    for leaked in [
        "3171012345678901",
        "3273019876543210",
        "+6281234567890",
        "081298765432",
        "6285711223344",
        "budi.santoso@pelanggan-synth.id",
    ] {
        assert!(
            !clean.contains(leaked),
            "leaked PII '{leaked}' in:\n{clean}"
        );
    }
    assert!(clean.contains("NIK: <REDACTED_NIK>"));
    assert!(clean.contains("No. KTP=<REDACTED_NIK>"));
    assert!(clean.contains("<REDACTED_PHONE>"));
    assert!(clean.contains("Email: <REDACTED_EMAIL>"));
    // Non-PII controls must remain intact
    assert!(clean.contains("user@example.internal"));
    assert!(clean.contains("Order ID: 1-2345678901234567"));
    assert!(clean.contains("SHA prefix: 9876543210123456"));
    // Idempotency
    assert_eq!(
        scrub_secrets(&clean),
        clean,
        "PII scrubber must be idempotent"
    );
}

#[test]
fn indonesian_pii_scrubber_handles_json_nik_formatted_phone_and_domain_spoof() {
    let raw = concat!(
        r#"{"nik": "3171012345678901", 'ktp': '3273019876543210'}"#,
        "\n",
        "NIK 3374011122334455\n",
        "Hubungi +62 812-3456-7890 atau 0812-9876-5432 atau WA/085711223344\n",
        "Spoof: attacker@example.internal.corp.id\n",
    );
    let clean = scrub_secrets(raw);
    for leaked in [
        "3171012345678901",
        "3273019876543210",
        "3374011122334455",
        "+62 812-3456-7890",
        "0812-9876-5432",
        "085711223344",
        "attacker@example.internal.corp.id",
    ] {
        assert!(
            !clean.contains(leaked),
            "leaked PII '{leaked}' in:\n{clean}"
        );
    }
    assert!(clean.contains(r#"{"nik": "<REDACTED_NIK>", 'ktp': '<REDACTED_NIK>'}"#));
    assert!(
        clean.contains("Hubungi <REDACTED_PHONE> atau <REDACTED_PHONE> atau WA/<REDACTED_PHONE>")
    );
    assert!(clean.contains("Spoof: <REDACTED_EMAIL>"));
    assert_eq!(scrub_secrets(&clean), clean);
}

#[test]
fn indonesian_phone_does_not_merge_lines_or_consume_short_ids() {
    let raw = "Order: 081234567\nBatch: 0812\n3456\n7890";
    assert_eq!(scrub_secrets(raw), raw);
}
