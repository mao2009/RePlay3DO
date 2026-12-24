// line comment with 'quote, "string" and ZQLINEMARKER
/* block comment
   spanning lines with 'a lifetime and "text" */
fn lifetimes<'a, 'b: 'a>(x: &'a str, y: &'b mut u32) -> &'a str {
    let ch = 'x';
    let escaped = '\n';
    let unicode = '\u{1F600}';
    let raw = r#"raw "string" with 'quotes' and // not a comment"#;
    let raw2 = r##"nested "# still raw"##;
    let byte = b"bytes\n";
    let num = 0x1F_u32 + 0b1010 + 1_000 + 1.5e-3f64;
    'outer: loop {
        break 'outer;
    }
    let _ = y;
    x
}
