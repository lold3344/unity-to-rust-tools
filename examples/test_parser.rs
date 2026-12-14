use unity_parse::parse_str;
use unity_parse::UnityNode;

fn dump(node: &UnityNode, depth: usize) {
    let pad = "  ".repeat(depth);
    eprintln!(
        "{}name={:?} value={:?} children={}",
        pad,
        node.name,
        node.value,
        node.children.len()
    );
    for c in &node.children {
        dump(c, depth + 1);
    }
}

fn main() {
    let src = "--- !u!21 &2100000\nMaterial:\n  m_Name: test\n  m_SavedProperties:\n    m_Floats:\n      _Glossiness: 0.5\n";
    let file = parse_str(src, "t.mat").unwrap();
    let doc = file.documents[0].as_object().unwrap();
    dump(&doc.data, 0);
}
