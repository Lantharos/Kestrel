pub(super) fn merge(existing: &str, ours: &[(&str, String)]) -> String {
    let kept = existing.lines().filter(|line| {
        let key = line.split(':').next().unwrap_or_default().trim();
        !ours.iter().any(|(name, _)| *name == key)
    });
    let mut merged: String = kept.map(|line| format!("{line}\n")).collect();
    for (name, value) in ours {
        merged.push_str(&format!("{name}:\t{value}\n"));
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::merge;

    #[test]
    fn keeps_the_users_own_resources_and_replaces_ours() {
        let existing = "XTerm*faceName:\tMonospace\nXft.dpi:\t96\nxcalc*background: gray\n";
        let merged = merge(existing, &[("Xft.dpi", "192".to_owned())]);
        assert_eq!(
            merged,
            "XTerm*faceName:\tMonospace\nxcalc*background: gray\nXft.dpi:\t192\n"
        );
    }
}
