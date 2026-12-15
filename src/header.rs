const URL: &str = "(https://adhi.ski/git/rbxasset-cli)";

const LOGO: &str = r"
.MMMMMMMMMMMMMMMMMM
MMMMMMMMMMMMMMMMMMx
MMMX         cMMMO
MMMX        ;MMMK
xMMMMMMMMMd'MMMN
MMMMMMMMMO.MMMM
MMMX      MMMM.
MMMX     MMMM.
MMMX    NMMM,
MMMX   KMMMMMMMMMMN
MMM   .MMMMMMMMMMMMM";

/// Title, project URL and (optionally) the ASCII logo.
pub fn main_head(with_logo: bool) -> String {
    let title = format!("Roblox API Shell Tool - v{}", env!("CARGO_PKG_VERSION"));

    let mut parts = vec![title, URL.to_string()];
    if with_logo {
        parts.push(format!("{LOGO}\n\n"));
    }

    parts.join("\n")
}
