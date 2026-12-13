//! Pixel art drawn by STClient itself (no third-party assets): a 5x7 block font for titles,
//! Minecraft-themed instance icons, and generated instance banners. Everything is rendered once
//! into a small texture and displayed with nearest-neighbour filtering.
use eframe::egui::{self, Color32, ColorImage, Pos2, Rect, TextureHandle, TextureOptions};
use std::collections::HashMap;

// ------------------------------------------------------------------ 5x7 title font

fn glyph(c: char) -> [u8; 7] {
    match c.to_ascii_uppercase() {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01111, 0b10000, 0b10000, 0b10011, 0b10001, 0b10001, 0b01111],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'J' => [0b00001, 0b00001, 0b00001, 0b00001, 0b10001, 0b10001, 0b01110],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        '0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        '.' => [0, 0, 0, 0, 0, 0b01100, 0b01100],
        ',' => [0, 0, 0, 0, 0b01100, 0b00100, 0b01000],
        '-' => [0, 0, 0, 0b11111, 0, 0, 0],
        ':' => [0, 0b01100, 0b01100, 0, 0b01100, 0b01100, 0],
        '!' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0, 0b00100],
        '?' => [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0, 0b00100],
        '\'' => [0b00100, 0b00100, 0b01000, 0, 0, 0, 0],
        '/' => [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000],
        '(' => [0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0b00100, 0b00010],
        ')' => [0b01000, 0b00100, 0b00010, 0b00010, 0b00010, 0b00100, 0b01000],
        '&' => [0b01100, 0b10010, 0b10100, 0b01000, 0b10101, 0b10010, 0b01101],
        _ => [0; 7],
    }
}

/// Width in points of `text` drawn with `pixel` sized blocks.
pub fn pixel_text_width(text: &str, pixel: f32) -> f32 {
    let n = text.chars().count() as f32;
    if n == 0.0 { 0.0 } else { (n * 6.0 - 1.0) * pixel }
}

/// Draws Minecraft-title-style block letters with a drop shadow.
pub fn pixel_text(painter: &egui::Painter, pos: Pos2, text: &str, pixel: f32, color: Color32, shadow: Color32) {
    for (layer, (off, col)) in [(pixel, shadow), (0.0, color)].into_iter().enumerate() {
        let _ = layer;
        let mut x = pos.x;
        for ch in text.chars() {
            let g = glyph(ch);
            for (row, bits) in g.iter().enumerate() {
                for col_i in 0..5 {
                    if bits & (1 << (4 - col_i)) != 0 {
                        let r = Rect::from_min_size(egui::pos2(x + col_i as f32 * pixel + off, pos.y + row as f32 * pixel + off), egui::vec2(pixel, pixel));
                        painter.rect_filled(r, 0.0, col);
                    }
                }
            }
            x += 6.0 * pixel;
        }
    }
}

/// Adds a block-letter heading as a widget.
pub fn pixel_heading(ui: &mut egui::Ui, text: &str, pixel: f32, color: Color32) -> egui::Response {
    let size = egui::vec2(pixel_text_width(text, pixel) + pixel, 8.0 * pixel);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    let shadow = if ui.visuals().dark_mode { Color32::from_black_alpha(160) } else { Color32::from_black_alpha(45) };
    pixel_text(ui.painter(), rect.min, text, pixel, color, shadow);
    resp
}

// ------------------------------------------------------------------ icons

pub struct IconDef { pub id: &'static str, pub label: &'static str, rows: [&'static str; 8] }

fn pal(c: char) -> Option<Color32> {
    let rgb = |r, g, b| Some(Color32::from_rgb(r, g, b));
    match c {
        '.' => None,
        'k' => rgb(20, 20, 22),    'K' => rgb(55, 55, 60),
        'w' => rgb(250, 250, 250), 'W' => rgb(214, 222, 230),
        'G' => rgb(94, 157, 52),   'g' => rgb(124, 189, 72),  'd' => rgb(60, 112, 36),
        'b' => rgb(134, 96, 67),   'B' => rgb(100, 70, 48),   'n' => rgb(160, 120, 84),
        's' => rgb(128, 128, 128), 'S' => rgb(160, 160, 160), 'x' => rgb(96, 96, 98),
        'y' => rgb(250, 214, 64),  'Y' => rgb(255, 242, 140), 'o' => rgb(204, 150, 30),
        'c' => rgb(92, 219, 213),  'C' => rgb(190, 255, 250), 't' => rgb(32, 150, 140),
        'e' => rgb(23, 221, 98),   'E' => rgb(140, 255, 180), 'f' => rgb(10, 140, 60),
        'r' => rgb(200, 40, 40),   'R' => rgb(240, 90, 80),   'm' => rgb(120, 15, 20),
        'p' => rgb(240, 160, 170), 'P' => rgb(220, 120, 140), 'v' => rgb(150, 60, 200),
        'V' => rgb(60, 20, 90),    'u' => rgb(60, 110, 220),  'U' => rgb(120, 170, 255),
        'a' => rgb(230, 120, 20),  'A' => rgb(255, 170, 60),  'h' => rgb(180, 140, 90),
        'j' => rgb(220, 200, 140), 'J' => rgb(240, 225, 170), 'l' => rgb(160, 210, 255),
        'q' => rgb(110, 20, 25),   'Q' => rgb(150, 40, 40),   'i' => rgb(210, 210, 214),
        'z' => rgb(70, 130, 70),   'Z' => rgb(40, 90, 50),    'T' => rgb(80, 220, 120),
        _ => rgb(255, 0, 255),
    }
}

pub const ICONS: &[IconDef] = &[
    IconDef { id: "creeper", label: "Creeper", rows: ["gGgGgGdg", "GgdgGgGd", "GkkGgkkG", "gkkdGkkg", "GgdkkgGd", "gGkkkkgG", "dGkgdkGg", "gGkGgkdG"] },
    IconDef { id: "grass", label: "Grass block", rows: ["GgGGgGGg", "gGdGgGdG", "bGbbGbbG", "bbBbbbBb", "bBbbnbbb", "bbbBbbBb", "Bbnbbbbn", "bbBbbBbb"] },
    IconDef { id: "snowy_grass", label: "Snowy grass", rows: ["wwWwwwWw", "wWwwWwww", "bwbbwbbw", "bbBbbbBb", "bBbbnbbb", "bbbBbbBb", "Bbnbbbbn", "bbBbbBbb"] },
    IconDef { id: "gold_block", label: "Gold block", rows: ["YYYYYYYy", "Yyyyyyyo", "YyYyyyyo", "Yyyyyyyo", "Yyyyyyyo", "YyyyyYyo", "Yyyyyyyo", "yooooooo"] },
    IconDef { id: "gold_ingot", label: "Gold ingot", rows: ["........", "........", "...YYYY.", "..YyyyyY", ".Yyyyyyo", "Yyyyyyoo", "oooooo..", "........"] },
    IconDef { id: "diamond", label: "Diamond", rows: ["........", "..CCCC..", ".CccccC.", "Ccccccct", ".cccctt.", "..cctt..", "...tt...", "........"] },
    IconDef { id: "emerald", label: "Emerald", rows: ["...EE...", "..EeeE..", ".EeeeeE.", ".eeeeef.", ".eeeeef.", ".eeeeff.", "..efff..", "...ff..."] },
    IconDef { id: "diamond_block", label: "Diamond block", rows: ["CCCCCCCc", "Cccccctt", "CcCcccct", "Cccccctt", "Cccccctt", "CccccCct", "Cccccctt", "cttttttt"] },
    IconDef { id: "iron_block", label: "Iron block", rows: ["wwwwwwwi", "wiiiiiis", "wiWiiiis", "wiiiiiis", "wiiiiiis", "wiiiiWis", "wiiiiiis", "isssssss"] },
    IconDef { id: "tnt", label: "TNT", rows: ["rRrRrRrR", "rrmrrmrr", "wwwwwwww", "wkwkwwkw", "wwwwwwww", "rrmrrmrr", "rRrRrRrR", "rrrrrrrr"] },
    IconDef { id: "stone", label: "Stone", rows: ["sSsssxss", "ssssSsss", "sxsssssS", "ssSsxsss", "ssssssxs", "Sssxssss", "sssssSss", "xssSssss"] },
    IconDef { id: "cobblestone", label: "Cobblestone", rows: ["SSsxSSSx", "SsxxSssx", "xxSSxxss", "SSssxSSs", "ssxxSssx", "xSSsxxSS", "Sssxssss", "xxsSSxxs"] },
    IconDef { id: "dirt", label: "Dirt", rows: ["bbBbbnbb", "bnbbBbbb", "bbbbbbBb", "Bbbnbbbb", "bbbbBbnb", "bnbbbbbb", "bbBbbnbB", "bbbbbbbb"] },
    IconDef { id: "sand", label: "Sand", rows: ["jjJjjjjj", "jjjjjJjj", "Jjjjjjjh", "jjjhjjjj", "jjjjjjJj", "jJjjjhjj", "jjjjjjjj", "jhjjJjjj"] },
    IconDef { id: "oak_log", label: "Oak log", rows: ["BbBnBbBn", "bBnBbBnb", "BbBnBbBn", "bBnBbBnb", "BbBnBbBn", "bBnBbBnb", "BbBnBbBn", "bBnBbBnb"] },
    IconDef { id: "planks", label: "Oak planks", rows: ["hhhhjhhh", "hhhhhhhh", "BBBBBBBB", "hhjhhhhh", "hhhhhhhh", "BBBBBBBB", "hhhhhhjh", "BBBBBBBB"] },
    IconDef { id: "crafting_table", label: "Crafting table", rows: ["BhhhhhhB", "hBhhhhBh", "hhBbbBhh", "BBBBBBBB", "bhhbbhhb", "bhsbbshb", "bhhbbhhb", "BBBBBBBB"] },
    IconDef { id: "furnace", label: "Furnace", rows: ["SSSSSSSS", "SssssssS", "SsxxxxsS", "SxkkkkxS", "SxkaAkxS", "SxkAakxS", "SsxxxxsS", "SSSSSSSS"] },
    IconDef { id: "chest", label: "Chest", rows: ["BBBBBBBB", "BhhhhhhB", "BhhhhhhB", "BBBiiBBB", "BhhiihhB", "BhhhhhhB", "BhhhhhhB", "BBBBBBBB"] },
    IconDef { id: "bookshelf", label: "Bookshelf", rows: ["hhhhhhhh", "rUeyRuGr", "rUeyRuGr", "hhhhhhhh", "uGrUeyRu", "uGrUeyRu", "hhhhhhhh", "BBBBBBBB"] },
    IconDef { id: "pumpkin", label: "Pumpkin", rows: ["...dd...", "aAaaAaaa", "aaAaaAaa", "AaaaaaaA", "aaAaaAaa", "aaaAaaaa", "AaaaaAaa", "aaAaaaaA"] },
    IconDef { id: "jack_o_lantern", label: "Jack o'lantern", rows: ["...dd...", "aAaaAaaa", "aYYaaYYa", "aYYaaYYa", "aaaaaaaa", "aYyYYyYa", "aaYyyYaa", "aaaaaaaa"] },
    IconDef { id: "melon", label: "Melon", rows: ["GgGzGgGz", "gGzGgGzG", "GzGgGzGg", "zGgGzGgG", "GgGzGgGz", "gGzGgGzG", "GzGgGzGg", "zGgGzGgG"] },
    IconDef { id: "netherrack", label: "Netherrack", rows: ["QqQmQqQQ", "qQqQQmqQ", "QmQqQqQq", "QqQQmQqQ", "mQqQqQQm", "QqQmQqQq", "QQqQqmQQ", "qQmQQqQq"] },
    IconDef { id: "obsidian", label: "Obsidian", rows: ["VkVVkVVk", "kVvkVkVV", "VVkVVvkV", "kVVkVVkV", "VkvVkVVk", "VVkVVkvV", "kVVkVkVV", "VkVVvVkV"] },
    IconDef { id: "lava", label: "Lava", rows: ["aAaaYaaA", "AaYaaAaa", "aaAaaaYa", "YaaAaAaa", "aAaaYaaA", "aaYaaAaa", "AaaAaaYa", "aYaaAaaa"] },
    IconDef { id: "water", label: "Water", rows: ["uUuuuUuu", "uuuUuuuU", "UuuuuuUu", "uuUuUuuu", "uuuuuUuu", "uUuuuuuU", "uuuUuuuu", "UuuuuUuu"] },
    IconDef { id: "glowstone", label: "Glowstone", rows: ["YyoYYyoY", "yYYyoYYy", "oyYYyyoY", "YYyoYYyY", "yoYYyYoy", "YYyYoyYY", "oYyyYYyo", "yYoYyoYy"] },
    IconDef { id: "ice", label: "Ice", rows: ["llllllUl", "lUllllll", "llllUlll", "llllllll", "lllllllU", "llUlllll", "llllllll", "Ulllllll"] },
    IconDef { id: "redstone", label: "Redstone", rows: ["........", "..R..R..", ".RrR.rR.", "..rRRr..", "..RrrR..", ".rR.Rr..", "..R..R..", "........"] },
    IconDef { id: "ender_pearl", label: "Ender pearl", rows: ["........", "..tttt..", ".tcCctt.", ".tCcttt.", ".tcttft.", ".ttttft.", "..tfff..", "........"] },
    IconDef { id: "apple", label: "Apple", rows: ["....B...", "...Bg...", ".rRrrr..", "rRRrrrr.", "rRrrrrr.", "rrrrrrm.", ".rrrrm..", "..mmm..."] },
    IconDef { id: "diamond_sword", label: "Diamond sword", rows: [".....CCC", "....CccC", "...CccC.", "B.CccC..", ".BccC...", "..BB....", ".B..B...", "B......."] },
    IconDef { id: "pickaxe", label: "Pickaxe", rows: ["..CCCC..", ".Cc..cC.", "C...h..C", "....h...", "...h....", "..h.....", ".h......", "h......."] },
    IconDef { id: "slime", label: "Slime", rows: ["TTTTTTTT", "TeeeeeeT", "TekeekeT", "TekeekeT", "TeeeeeeT", "TeekkeeT", "TeeeeeeT", "TTTTTTTT"] },
    IconDef { id: "pig", label: "Pig", rows: ["pppppppp", "pPpppPpp", "pkwppwkp", "pppppppp", "ppPPPPpp", "ppPmmPpp", "ppPPPPpp", "pppppppp"] },
    IconDef { id: "zombie", label: "Zombie", rows: ["ZZZZZZZZ", "ZzZZzZZz", "zzzzzzzz", "zkkzzkkz", "zzzZZzzz", "zzZzzZzz", "zzzzzzzz", "zZzzzzZz"] },
    IconDef { id: "skeleton", label: "Skeleton", rows: ["iiiiiiii", "iWiiiiWi", "iiiiiiii", "ikkiikki", "iiiKKiii", "iiiiiiii", "ikkkkkki", "iiiiiiii"] },
    IconDef { id: "enderman", label: "Enderman", rows: ["kkkkkkkk", "kKkkkkKk", "kkkkkkkk", "kkkkkkkk", "vVvkkvVv", "kkkkkkkk", "kkkkkkkk", "kKkkkkKk"] },
    IconDef { id: "cake", label: "Cake", rows: ["........", ".wwrwww.", "wwwwwwrw", "wrwwwwww", "hhhhhhhh", "jJjjjJjj", "hhhhhhhh", "........"] },
    IconDef { id: "heart", label: "Heart", rows: ["........", ".rr..rr.", "rRrrrrrr", "rRrrrrrr", ".rrrrrr.", "..rrrr..", "...rr...", "........"] },
    IconDef { id: "nether_star", label: "Nether star", rows: ["...w....", "...ww...", "w.wWw..w", ".wWWWWw.", "..wWWw..", ".wwWWww.", "w..ww..w", "...w...."] },
];

pub fn icon_def(id: &str) -> Option<&'static IconDef> { ICONS.iter().find(|i| i.id == id) }

pub fn icon_image(def: &IconDef) -> ColorImage {
    let mut img = ColorImage::new([8, 8], Color32::TRANSPARENT);
    for (y, row) in def.rows.iter().enumerate() {
        for (x, ch) in row.chars().take(8).enumerate() {
            if let Some(c) = pal(ch) { img[(x, y)] = c; }
        }
    }
    img
}

// ------------------------------------------------------------------ generated banners

fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325u64, |a, b| (a ^ b as u64).wrapping_mul(0x100000001b3))
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; self.0 }
    fn range(&mut self, n: u64) -> u64 { if n == 0 { 0 } else { self.next() % n } }
}

fn lerp(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}
fn c(r: u8, g: u8, b: u8) -> Color32 { Color32::from_rgb(r, g, b) }

/// A 96x36 pixel landscape: biome from the loader, time of day and terrain from the version.
pub fn banner_image(mc_version: &str, loader: Option<&str>) -> ColorImage {
    const W: usize = 96;
    const H: usize = 36;
    let seed = hash(&format!("{mc_version}|{}", loader.unwrap_or("vanilla"))) | 1;
    let mut rng = Rng(seed);
    let mut img = ColorImage::new([W, H], Color32::BLACK);

    // biome: (surface, surface highlight, sub-surface, tree leaves, tree log)
    let (top, top_hi, sub, leaves, log, nether) = match loader {
        Some("fabric") => (c(110, 170, 60), c(140, 200, 80), c(134, 96, 67), c(70, 140, 50), c(200, 190, 170), false), // birch forest
        Some("quilt") => (c(120, 170, 70), c(240, 170, 200), c(134, 96, 67), c(240, 160, 200), c(90, 50, 60), false),   // cherry grove
        Some("forge") => (c(130, 130, 136), c(250, 250, 250), c(100, 100, 104), c(40, 90, 60), c(90, 64, 40), false),   // snowy mountains
        Some("neoforge") => (c(150, 40, 40), c(180, 70, 50), c(110, 30, 32), c(160, 40, 90), c(60, 20, 70), true),      // nether
        _ => (c(94, 157, 52), c(124, 189, 72), c(134, 96, 67), c(60, 130, 40), c(100, 70, 48), false),                  // plains
    };
    let time = rng.range(4); // 0 day, 1 sunset, 2 night, 3 morning
    let (sky_top, sky_bot) = if nether { (c(60, 10, 12), c(150, 50, 30)) } else {
        match time { 0 => (c(90, 150, 240), c(170, 210, 255)), 1 => (c(70, 60, 140), c(250, 150, 90)), 2 => (c(10, 14, 40), c(40, 50, 100)), _ => (c(120, 170, 230), c(250, 220, 170)) }
    };
    for y in 0..H { let col = lerp(sky_top, sky_bot, y as f32 / H as f32); for x in 0..W { img[(x, y)] = col; } }
    if !nether {
        // sun or moon
        let (sx, sy) = (8 + rng.range(70) as usize, 3 + rng.range(5) as usize);
        let body = if time == 2 { c(230, 230, 240) } else { c(255, 240, 130) };
        for dy in 0..4 { for dx in 0..4 { img[(sx + dx, sy + dy)] = body; } }
        if time == 2 { for _ in 0..25 { let (x, y) = (rng.range(W as u64) as usize, rng.range(14) as usize); img[(x, y)] = c(220, 220, 255); } }
        // clouds
        for _ in 0..3 {
            let (cx, cy, w) = (rng.range(W as u64) as usize, 2 + rng.range(8) as usize, 6 + rng.range(10) as usize);
            for x in cx..(cx + w).min(W) { img[(x, cy)] = c(245, 245, 250); if x % 3 != 0 { img[(x, cy + 1)] = c(230, 232, 240); } }
        }
    } else {
        for _ in 0..12 { let (x, y) = (rng.range(W as u64) as usize, rng.range(20) as usize); img[(x, y)] = c(255, 160, 60); } // embers
    }
    // terrain heights: smoothed random walk
    let mut heights = vec![0usize; W];
    let mut h = 22.0f32 + rng.range(4) as f32;
    let mountains = matches!(loader, Some("forge"));
    for x in 0..W {
        let step = (rng.range(100) as f32 / 100.0 - 0.5) * if mountains { 3.0 } else { 1.2 };
        h = (h + step).clamp(if mountains { 10.0 } else { 18.0 }, 30.0);
        heights[x] = h as usize;
    }
    for x in 1..W - 1 { heights[x] = (heights[x - 1] + heights[x] + heights[x + 1]) / 3; }
    let stone = if nether { c(90, 20, 24) } else { c(125, 125, 128) };
    for x in 0..W {
        let t = heights[x];
        for y in t..H {
            let d = y - t;
            let mut col = if d == 0 { if mountains && t < 18 { top_hi } else { top } } else if d < 4 { sub } else { stone };
            if d >= 4 && rng.range(30) == 0 { col = if nether { c(250, 200, 80) } else { [c(30, 30, 30), c(220, 190, 70), c(90, 220, 210)][rng.range(3) as usize] }; }
            if d == 0 && rng.range(5) == 0 && !mountains { col = top_hi; }
            img[(x, y)] = col;
        }
    }
    // lava lake for the nether, trees otherwise
    if nether {
        let lx = 20 + rng.range(50) as usize;
        for x in lx..(lx + 14).min(W) { let y = heights[x]; img[(x, y)] = c(255, 140, 20); if y + 1 < H { img[(x, y + 1)] = c(230, 90, 10); } }
    }
    let trees = if mountains { 2 } else { 3 + rng.range(4) as usize };
    for _ in 0..trees {
        let x = 3 + rng.range((W - 6) as u64) as usize;
        let base = heights[x];
        if base < 7 { continue; }
        let trunk = 3 + rng.range(2) as usize;
        for y in (base - trunk)..base { img[(x, y)] = log; }
        let top_y = base - trunk;
        for dy in 0..3usize {
            for dx in 0..5usize {
                let (xx, yy) = ((x + dx).saturating_sub(2), top_y.saturating_sub(3 - dy));
                if xx < W && !(dy == 0 && (dx == 0 || dx == 4)) {
                    img[(xx, yy)] = if rng.range(4) == 0 { lerp(leaves, Color32::WHITE, 0.15) } else { leaves };
                }
            }
        }
    }
    img
}

// ------------------------------------------------------------------ texture cache

#[derive(Default)]
pub struct Art {
    tex: HashMap<String, TextureHandle>,
}

impl Art {
    fn get_or(&mut self, ctx: &egui::Context, key: String, make: impl FnOnce() -> ColorImage) -> TextureHandle {
        self.tex.entry(key.clone()).or_insert_with(|| ctx.load_texture(key, make(), TextureOptions::NEAREST)).clone()
    }
    pub fn icon(&mut self, ctx: &egui::Context, id: &str) -> Option<TextureHandle> {
        let def = icon_def(id)?;
        Some(self.get_or(ctx, format!("icon:{id}"), || icon_image(def)))
    }
    pub fn banner(&mut self, ctx: &egui::Context, mc: &str, loader: Option<&str>) -> TextureHandle {
        self.get_or(ctx, format!("banner:{mc}:{}", loader.unwrap_or("vanilla")), || banner_image(mc, loader))
    }
}

/// Default icon for an instance without a chosen one: picked from the loader, so it is meaningful.
pub fn default_icon(loader: Option<&str>) -> &'static str {
    match loader { Some("fabric") => "oak_log", Some("quilt") => "slime", Some("forge") => "furnace", Some("neoforge") => "netherrack", _ => "grass" }
}

/// Paints a texture covering `rect` (cropped like CSS background-size: cover).
pub fn paint_cover(painter: &egui::Painter, rect: Rect, tex: &TextureHandle, rounding: f32, tint: Color32) {
    let ts = tex.size_vec2();
    let (rw, rh) = (rect.width(), rect.height());
    let scale = (rw / ts.x).max(rh / ts.y);
    let (uw, uh) = (rw / (ts.x * scale), rh / (ts.y * scale));
    let uv = Rect::from_min_max(egui::pos2((1.0 - uw) / 2.0, (1.0 - uh) / 2.0), egui::pos2((1.0 + uw) / 2.0, (1.0 + uh) / 2.0));
    let mut mesh = egui::Mesh::with_texture(tex.id());
    mesh.add_rect_with_uv(rect, uv, tint);
    if rounding <= 0.0 {
        painter.add(egui::Shape::mesh(mesh));
    } else {
        // rounded: draw the image then mask the corners with the background is not possible here,
        // so use a textured rounded rect
        painter.add(egui::epaint::RectShape {
            rect, rounding: egui::Rounding::same(rounding), fill: tint, stroke: egui::Stroke::NONE,
            blur_width: 0.0, fill_texture_id: tex.id(), uv,
        });
    }
}
