use std::{fs, path::PathBuf};

pub struct Config { pub size: i32, pub opacity: i32, pub margin: i32, pub items: Vec<String> }

impl Config {
    pub fn parse(text: &str) -> Self {
        let mut c = Config { size: 48, opacity: 100, margin: 8, items: vec![] };
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            match line.split_once('=') {
                Some(("size", v)) => c.size = v.parse().unwrap_or(48).clamp(24, 96),
                Some(("opacity", v)) => c.opacity = v.parse().unwrap_or(100).clamp(10, 100),
                Some(("margin", v)) => c.margin = v.parse().unwrap_or(8).clamp(0, 60),
                Some(("item", v)) => c.items.push(v.into()),
                _ => {}
            }
        }
        if c.items.is_empty() {
            c.items = ["@start", "@search", r"C:\Windows\explorer.exe", r"C:\Windows\System32\notepad.exe"].map(String::from).to_vec();
        }
        c
    }
    fn path() -> PathBuf {
        PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("RustMacDock").join("config.txt")
    }
    pub fn load() -> Self { Self::parse(&fs::read_to_string(Self::path()).unwrap_or_default()) }
    pub fn save(&self) {
        let mut s = format!("size={}\nopacity={}\nmargin={}\n", self.size, self.opacity, self.margin);
        for i in &self.items { s += &format!("item={i}\n"); }
        let p = Self::path();
        if let Some(d) = p.parent() { let _ = fs::create_dir_all(d); }
        if let Err(e) = fs::write(p, s) { eprintln!("config: {e}"); }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses() {
        let c = super::Config::parse("size=500\nitem=a.exe");
        assert_eq!((c.size, c.items.len()), (96, 1));
    }
}
