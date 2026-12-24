/* outer block comment /* nested comment with 'a and "text" */ still outer ZQNESTEDMARKER */
fn first<'a>(x: &'a str) -> &'a str {
    let ch = 'a';
    let underscore = '_';
    let quote = '\'';
    x
}

fn second<'_>(x: &'_ str) -> &'_ str {
    // a lifetime underscore is not a char literal
    x
}
