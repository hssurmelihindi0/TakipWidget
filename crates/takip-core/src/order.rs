//! Ana görünümdeki araç / hesap kartlarının sırası: sabitlenenler üstte, sonra kullanıcının sırası.
//! Kart anahtarı profil kimliğidir ("claude_code:default").

/// Kartları sıralar. Sırada olmayan (yeni / bilinmeyen) kartlar kendi grubunun sonunda,
/// aralarındaki doğal sıra korunarak durur.
pub fn sort_cards<T>(items: &mut [T], key: impl Fn(&T) -> &str, order: &[String], pinned: &[String]) {
    items.sort_by_cached_key(|i| {
        let k = key(i);
        (!pinned.iter().any(|p| p == k), order.iter().position(|o| o == k).unwrap_or(usize::MAX))
    });
}

/// Ekrandaki kartların yeni sırasını kayıtlı sıraya işler. Şu an görünmeyen kartlar yerini
/// korur; kayıtta olmayanlar sona eklenir. `visible` boşsa kayıt değişmez.
pub fn merge_order(saved: &[String], visible: &[String]) -> Vec<String> {
    let mut vis: Vec<&String> = vec![];
    for v in visible {
        if !vis.contains(&v) {
            vis.push(v);
        }
    }
    let mut next = vis.iter();
    let mut out: Vec<String> = vec![];
    for s in saved {
        let v = if vis.contains(&s) { next.next().map(|x| (*x).clone()) } else { Some(s.clone()) };
        if let Some(v) = v {
            if !out.contains(&v) {
                out.push(v);
            }
        }
    }
    for v in next {
        if !out.contains(v) {
            out.push((*v).clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }
    fn sorted(items: &str, order: &str, pinned: &str) -> Vec<String> {
        let mut i = v(items);
        sort_cards(&mut i, |s| s, &v(order), &v(pinned));
        i
    }

    #[test]
    fn pinned_first_then_saved_order() {
        assert_eq!(sorted("a b c d", "", ""), v("a b c d"));
        assert_eq!(sorted("a b c d", "c a b d", ""), v("c a b d"));
        assert_eq!(sorted("a b c d", "c a b d", "d a"), v("a d c b"));
    }

    #[test]
    fn unknown_and_new_cards_keep_natural_order_at_group_end() {
        // "x" ve "y" kayıtta yok; "gone" artık ekranda yok.
        assert_eq!(sorted("x a y b", "b gone a", ""), v("b a x y"));
        assert_eq!(sorted("x a y b", "b a", "y gone"), v("y b a x"));
    }

    #[test]
    fn merge_keeps_hidden_cards_in_place_and_appends_new_ones() {
        assert_eq!(merge_order(&v(""), &v("b a")), v("b a"));
        assert_eq!(merge_order(&v("a hidden b c"), &v("c a b")), v("c hidden a b"));
        assert_eq!(merge_order(&v("a hidden b"), &v("new b a")), v("new hidden b a"));
        assert_eq!(merge_order(&v("a b"), &v("")), v("a b"));
        assert_eq!(merge_order(&v("a a b"), &v("b b a")), v("b a"));
    }
}
