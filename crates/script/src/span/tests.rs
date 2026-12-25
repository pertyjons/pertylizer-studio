use super::*;

#[test]
fn span_merge_and_len() {
    let a = Span::new(2, 5);
    let b = Span::new(8, 10);
    assert_eq!(a.to(b), Span::new(2, 10));
    assert_eq!(a.len(), 3);
    assert!(!a.is_empty());
    assert!(Span::new(4, 4).is_empty());
}

#[test]
fn linecol_resolves_across_newlines() {
    let src = "ab\ncde\nf";
    assert_eq!(LineCol::resolve(src, 0), LineCol { line: 1, col: 1 });
    assert_eq!(LineCol::resolve(src, 1), LineCol { line: 1, col: 2 });
    assert_eq!(LineCol::resolve(src, 3), LineCol { line: 2, col: 1 });
    assert_eq!(LineCol::resolve(src, 7), LineCol { line: 3, col: 1 });
}
