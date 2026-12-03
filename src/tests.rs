use super::{ContainerRow, ImageRow, WslcContainer, WslcImage, parse_wslc_rows, wslc_json};

const IMAGE: &str = r#"{"Repository":"sample","Tag":"latest","ID":"sha256:abc","CreatedAt":"2026-12-03 12:00:00 +0000 UTC","CreatedSince":"6 hours ago","Size":"843MB"}"#;

#[test]
fn status_keeps_only_the_first_nonempty_line() {
    assert_eq!(
        super::status_line("\r\n  镜像正在使用 \r\n镜像 ID：abc\n详情"),
        "镜像正在使用"
    );
    assert_eq!(super::status_line("正在拉取镜像…"), "正在拉取镜像…");
}

#[test]
fn formatted_images_are_read_as_a_stream() {
    let input = format!("{IMAGE}\r\n{IMAGE}\r\n");
    let rows: Vec<_> = parse_wslc_rows::<WslcImage>(&input)
        .unwrap()
        .into_iter()
        .map(ImageRow::from)
        .collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].id, "sha256:abc");
    assert_eq!(rows[1].command_target(), "sample:latest");
    assert_eq!(rows[1].size, "843MB");
    assert_eq!(rows[1].created_at, "6 hours ago");
}

#[test]
fn formatted_container_preserves_command_id_state_and_display_fields() {
    let input = r#"{"ID":"full-id","Names":"sample","Image":"local:latest","State":"running","Status":"Up 2 hours","Ports":"0.0.0.0:8080->80/tcp"}"#;
    let mut rows = parse_wslc_rows::<WslcContainer>(input).unwrap();
    assert_eq!(rows.len(), 1);
    let row = ContainerRow::from(rows.pop().unwrap());
    assert_eq!(row.id, "full-id");
    assert_eq!(row.names, "sample");
    assert_eq!(row.state, "running");
    assert_eq!(row.status, "Up 2 hours");
    assert_eq!(row.ports, "0.0.0.0:8080->80/tcp");
}

#[test]
fn raw_arrays_still_use_numeric_formatters() {
    let input =
        r#" [{"Repository":"<none>","Tag":"<none>","Id":"raw-id","Created":0,"Size":2000}]"#;
    let row = ImageRow::from(parse_wslc_rows::<WslcImage>(input).unwrap().pop().unwrap());
    assert_eq!(row.command_target(), "raw-id");
    assert_eq!(row.size, "2.00 KB");

    let input =
        r#"[{"Id":"raw-id","Name":"sample","Image":"sample:latest","State":3,"StateChangedAt":0}]"#;
    let row = ContainerRow::from(
        parse_wslc_rows::<WslcContainer>(input)
            .unwrap()
            .pop()
            .unwrap(),
    );
    assert_eq!(row.state, "exited");
    assert_eq!(row.ports, "-");
}

#[test]
fn empty_list_is_valid_but_invalid_records_are_not_skipped() {
    for empty in ["", " \r\n", "[]"] {
        assert!(parse_wslc_rows::<WslcImage>(empty).unwrap().is_empty());
    }
    assert!(parse_wslc_rows::<WslcImage>(&format!("{IMAGE}\n{{}}")).is_err());
    assert!(parse_wslc_rows::<WslcImage>(&format!("{IMAGE}\n{{")).is_err());
}

#[test]
#[ignore = "requires a working local WSLC installation"]
fn local_wslc_lists_parse() {
    let images = wslc_json::<WslcImage>(&["images", "--no-trunc", "--format", "json"]).unwrap();
    let containers =
        wslc_json::<WslcContainer>(&["ls", "--all", "--no-trunc", "--format", "json"]).unwrap();
    println!(
        "Parsed {} images and {} containers",
        images.len(),
        containers.len()
    );
}
