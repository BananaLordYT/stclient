//! Makes the mod search forgiving (word order, plurals, "pick up" = "pickup") and shows a project that
//! is on both Modrinth and CurseForge only once.
use crate::mods::{Project, Source};
use std::collections::HashSet;

/// Words that say nothing about which project is meant.
const FILLER: [&str; 11] = ["the", "a", "an", "for", "of", "and", "with", "to", "mod", "mods", "minecraft"];
/// Words in a title that only say which edition a file is.
const EDITION: [&str; 6] = ["fabric", "forge", "neoforge", "quilt", "edition", "mod"];
/// Most ways of writing one search that are tried.
const MAX_VARIANTS: usize = 4;

fn words(s: &str) -> Vec<String> {
    s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect()
}

/// Singular form, good enough for comparing: "villagers" -> "villager", "berries" -> "berry".
fn stem(w: &str) -> String {
    let n = w.chars().count();
    if n > 4 && w.ends_with("ies") { return format!("{}y", &w[..w.len() - 3]); }
    if n > 3 && w.ends_with('s') && !["ss", "us", "is"].iter().any(|e| w.ends_with(e)) { return w[..w.len() - 1].to_string(); }
    w.to_string()
}

fn stems(s: &str) -> Vec<String> { words(s).iter().map(|w| stem(w)).collect() }

/// The words of a search that matter.
fn terms(q: &str) -> Vec<String> {
    let all = words(q);
    let kept: Vec<&String> = all.iter().filter(|w| !FILLER.contains(&w.as_str())).collect();
    if kept.is_empty() { all.iter().map(|w| stem(w)).collect() } else { kept.into_iter().map(|w| stem(w)).collect() }
}

/// The ways to write a search: as typed, without plurals and filler, and with neighbouring words joined.
pub fn variants(q: &str) -> Vec<String> {
    let mut out = vec![q.trim().to_string()];
    let t = terms(q);
    let mut all = vec![t.join(" ")];
    if (2..=4).contains(&t.len()) {
        for i in 0..t.len() - 1 {
            let mut w = t.clone();
            let next = w.remove(i + 1);
            w[i].push_str(&next);
            all.push(w.join(" "));
        }
    }
    for v in all {
        if out.len() < MAX_VARIANTS && !v.is_empty() && !out.iter().any(|o| o.to_lowercase() == v) { out.push(v); }
    }
    out
}

/// Last part of the project's address ("https://modrinth.com/mod/villager-pickup" -> "villager-pickup").
fn slug(p: &Project) -> &str { p.url.trim_end_matches('/').rsplit('/').next().unwrap_or("") }

/// A title without what differs between sites: spaces, plurals, loader names, "(JEI)" after "Just Enough Items".
fn plain_title(title: &str) -> String {
    let all = words(title);
    let mut kept: Vec<&String> = all.iter().filter(|w| !EDITION.contains(&w.as_str())).collect();
    if kept.is_empty() { kept = all.iter().collect(); }
    if kept.len() > 2 {
        let initials: String = kept[..kept.len() - 1].iter().filter_map(|w| w.chars().next()).collect();
        if *kept[kept.len() - 1] == initials { kept.pop(); }
    }
    kept.into_iter().map(|w| stem(w)).collect()
}

/// How well a project fits the words: 4 = that is its name, 3 = all in the name, 2 = all in name and
/// description, 1 = some in the name, 0 = none.
fn fit(p: &Project, t: &[String]) -> u8 {
    if t.is_empty() { return 0; }
    let name = stems(&format!("{} {}", p.title, slug(p)));
    let mut text = name.clone();
    text.extend(stems(&p.description));
    // very short words must match a whole word, longer ones may be part of one ("PickupVillagers")
    let has = |hay: &[String], w: &String| hay.contains(w) || (w.chars().count() >= 3 && hay.concat().contains(w.as_str()));
    let set = |v: Vec<String>| v.into_iter().collect::<HashSet<String>>();
    let joined = t.concat();
    if set(stems(&p.title)) == set(t.to_vec()) || plain_title(&p.title) == joined || stems(slug(p)).concat() == joined { return 4; }
    if t.iter().all(|w| has(&name, w)) { return 3; }
    if t.iter().all(|w| has(&text, w)) { return 2; }
    if t.iter().any(|w| has(&name, w)) { 1 } else { 0 }
}

/// Best fits first; equally good ones keep their order.
pub fn rank(list: &mut Vec<Project>, q: &str) {
    if q.trim().is_empty() { return; }
    let ways: Vec<Vec<String>> = variants(q).iter().map(|v| terms(v)).collect();
    list.sort_by_cached_key(|p| std::cmp::Reverse(ways.iter().map(|t| fit(p, t)).max().unwrap_or(0)));
}

/// "xaero96" and "thexaero": the names share at least five characters in a row, or one contains the other.
fn same_author(a: &str, b: &str) -> bool {
    let (a, b) = (words(a).concat(), words(b).concat());
    if a.chars().count() < 3 || b.chars().count() < 3 { return false; }
    if a.contains(&b) || b.contains(&a) { return true; }
    let c: Vec<char> = a.chars().collect();
    c.windows(5).any(|w| b.contains(&w.iter().collect::<String>()))
}

/// Share of the longer words two descriptions have in common, 0.0 to 1.0.
fn overlap(a: &str, b: &str) -> f32 {
    let long = |s: &str| stems(s).into_iter().filter(|w| w.chars().count() > 3).collect::<HashSet<String>>();
    let (a, b) = (long(a), long(b));
    let least = a.len().min(b.len());
    if least == 0 { 0.0 } else { a.intersection(&b).count() as f32 / least as f32 }
}

/// Whether two results from different sites are the same project; a higher number is a surer match.
/// The name alone is not enough: different people publish different mods under the same name.
pub fn same_project(a: &Project, b: &Project) -> Option<u8> {
    if a.source == b.source { return None; }
    // a Fabric port and a Forge original are different downloads
    if !a.loaders.is_empty() && !b.loaders.is_empty() && !a.loaders.iter().any(|l| b.loaders.contains(l)) { return None; }
    let full = words(&a.title).concat() == words(&b.title).concat();
    let plain = plain_title(&a.title);
    let named = !plain.is_empty() && plain == plain_title(&b.title);
    let linked = !slug(a).is_empty() && slug(a) == slug(b);
    if !(full || named || linked) { return None; }
    let author = same_author(&a.author, &b.author);
    if !author && overlap(&a.description, &b.description) < 0.5 { return None; }
    Some(1 + u8::from(author) + 2 * u8::from(linked) + 4 * u8::from(full))
}

/// The project in `pool` that `p` is another listing of.
pub fn best_match<'a>(pool: &'a [Project], p: &Project) -> Option<&'a Project> {
    pool.iter().filter_map(|m| same_project(m, p).map(|s| (s, m))).max_by_key(|(s, _)| *s).map(|(_, m)| m)
}

fn note_ids(p: &mut Project, ids: Vec<String>) {
    for id in ids { if !p.also.contains(&id) { p.also.push(id); } }
}

/// Adds results to a list, keeping one entry per project.
pub fn merge(list: &mut Vec<Project>, new: Vec<Project>) {
    for mut p in new {
        if let Some(old) = list.iter_mut().find(|o| o.source == p.source && o.id == p.id) { note_ids(old, p.also); continue; }
        if p.source == Source::CurseForge {
            let hit = best_match(list, &p).map(|m| m.id.clone());
            match hit.and_then(|id| list.iter().position(|o| o.source == Source::Modrinth && o.id == id)) {
                Some(i) => note_ids(&mut list[i], vec![p.id]),
                None => list.push(p),
            }
            continue;
        }
        // a Modrinth project takes the place of its CurseForge listing
        let twins: Vec<usize> = (0..list.len()).filter(|i| same_project(&list[*i], &p).is_some()).collect();
        let ids = twins.iter().map(|i| list[*i].id.clone()).collect();
        note_ids(&mut p, ids);
        match twins.split_first() {
            None => list.push(p),
            Some((first, rest)) => {
                list[*first] = p;
                for i in rest.iter().rev() { list.remove(*i); }
            }
        }
    }
}

/// One from each list in turn.
pub fn interleave(lists: Vec<Vec<Project>>) -> Vec<Project> {
    let longest = lists.iter().map(|l| l.len()).max().unwrap_or(0);
    let mut out = vec![];
    for i in 0..longest { for l in &lists { if let Some(p) = l.get(i) { out.push(p.clone()); } } }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(source: Source, title: &str, author: &str, description: &str, loaders: &[&str]) -> Project {
        let slug = title.to_lowercase().replace(' ', "-");
        Project {
            source, id: format!("{title}/{author}"), title: title.into(), description: description.into(), author: author.into(),
            downloads: 1, url: format!("https://example.com/mod/{slug}"), icon_url: None, categories: vec![], game_versions: vec![],
            loaders: loaders.iter().map(|l| l.to_string()).collect(), also: vec![],
        }
    }
    use Source::{CurseForge as C, Modrinth as M};

    #[test]
    fn searches_are_tried_in_other_spellings() {
        assert_eq!(variants("pickup villagers")[..2], ["pickup villagers", "pickup villager"]);
        assert!(variants("pick up villagers").contains(&"pickup villager".to_string()));
        assert_eq!(variants("jei"), ["jei"]);
        assert_eq!(variants("Sodium"), ["Sodium"]);
        assert_eq!(variants(" "), [""]);
        assert_eq!(variants("minecraft"), ["minecraft"], "a search of only filler words still searches");
        assert_eq!(stem("berries"), "berry");
        assert_eq!(stem("glass"), "glass");
    }

    #[test]
    fn word_order_and_plurals_do_not_matter() {
        for q in ["pickup villagers", "pick up villagers", "villager pickup", "Villagers Pickup mod"] {
            let mut l = vec![p(M, "Guard Villagers", "a", "guards", &[]), p(M, "Click Things", "b", "pickup a villager by clicking", &[]), p(M, "Villager Pickup", "c", "", &[])];
            rank(&mut l, q);
            assert_eq!(l[0].title, "Villager Pickup", "{q}");
        }
    }

    #[test]
    fn one_entry_per_project() {
        let mut l = vec![];
        merge(&mut l, vec![
            p(C, "Just Enough Items (JEI)", "mezz", "View items and recipes", &["forge"]),
            p(M, "Just Enough Items", "mezz", "View items and recipes", &["forge", "fabric"]),
            p(C, "PickupVillager", "ehilynxin", "", &[]),
            p(M, "Pickup Villagers", "ehilynxin", "", &[]),
        ]);
        assert_eq!(l.len(), 2);
        assert!(l.iter().all(|x| x.source == M));
        assert_eq!(l[0].also, ["Just Enough Items (JEI)/mezz"], "remembers the other listing, so it counts as installed");
        // the same again from a later page
        merge(&mut l, vec![p(C, "Just Enough Items (JEI)", "mezz", "View items and recipes", &["forge"])]);
        assert_eq!((l.len(), l[0].also.len()), (2, 1));
    }

    #[test]
    fn different_projects_with_similar_names_both_stay() {
        for (a, b) in [
            (p(M, "Backpacks", "alice", "Leather bags worn on the back", &[]), p(C, "Backpacks", "bob", "Storage chests carried by llamas", &[])),
            (p(M, "Guard Villagers", "seymour", "Adds guards", &["forge"]), p(C, "Guard Villagers (Fabric)", "seymour", "Adds guards", &["fabric"])),
            (p(M, "Xaero's Minimap", "thexaero", "A minimap", &[]), p(C, "Xaero's Minimap (Fair-play Edition)", "xaero96", "A minimap", &[])),
            (p(M, "Just Enough Items", "mezz", "Recipes", &[]), p(C, "Just Enough Items (Legacy)", "astryxion", "Old recipes", &[])),
        ] {
            let mut l = vec![a];
            merge(&mut l, vec![b]);
            assert_eq!(l.len(), 2, "{}", l[0].title);
        }
    }
}
