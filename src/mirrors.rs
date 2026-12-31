use std::{process::Command, time::Instant};
const PARKED: &str = "# elvara-standby ";
const PATH: &str = "/etc/pacman.d/mirrorlist";
const CN: [&str; 5] = [
    "mirrors.ustc.edu.cn",
    "mirrors.bfsu.edu.cn",
    "mirrors.aliyun.com",
    "mirrors.zju.edu.cn",
    "mirrors.tuna.tsinghua.edu.cn",
];

fn valid(data: &[u8]) -> bool {
    data.len() > 8192
        && (data.starts_with(&[31, 139])
            || data.starts_with(&[40, 181, 47, 253])
            || data.starts_with(b"\xfd7zXZ"))
}
fn probe(server: &str) -> Option<u128> {
    let url = format!(
        "{}/core.db",
        server
            .replace("$repo", "core")
            .replace("$arch", "x86_64")
            .trim_end_matches('/')
    );
    let start = Instant::now();
    let out = Command::new("curl")
        .args([
            "-q",
            "-fsSL",
            "--proto",
            "=https",
            "--connect-timeout",
            "3",
            "--max-time",
            "8",
            "--max-filesize",
            "2097152",
            "--",
            &url,
        ])
        .output()
        .ok()?;
    (out.status.success() && valid(&out.stdout)).then(|| start.elapsed().as_millis())
}

fn candidates(text: &str, china: bool) -> (Vec<String>, Vec<String>) {
    let mut urls = Vec::new();
    let mut rest = Vec::new();
    if china {
        for host in CN {
            urls.push(format!("https://{host}/archlinux/$repo/os/$arch"));
        }
    }
    for line in text.lines() {
        let raw = line.strip_prefix(PARKED).unwrap_or(line);
        if let Some((key, value)) = raw.split_once('=') {
            if key.trim() == "Server" {
                let url = value.trim().to_owned();
                if url.starts_with("https://") {
                    if !urls.contains(&url) {
                        urls.push(url);
                    }
                } else {
                    rest.push(format!("{PARKED}{raw}"));
                }
                continue;
            }
        }
        rest.push(line.to_owned());
    }
    (urls, rest)
}

fn measure(urls: &[String]) -> Vec<(String, u128)> {
    std::thread::scope(|s| {
        let jobs: Vec<_> = urls
            .iter()
            .map(|url| s.spawn(move || probe(url).map(|ms| (url.clone(), ms))))
            .collect();
        jobs.into_iter()
            .filter_map(|job| job.join().ok().flatten())
            .collect()
    })
}

pub fn online() -> bool {
    let text = std::fs::read_to_string(PATH).unwrap_or_default();
    let (urls, _) = candidates(&text, true);
    urls.chunks(8)
        .take(3)
        .any(|batch| !measure(batch).is_empty())
}

fn rank(mut hits: Vec<(String, u128)>, error: &str) -> Vec<String> {
    hits.sort_by_key(|(url, ms)| {
        let host = url.split('/').nth(2).unwrap_or("");
        (error.contains(host), *ms)
    });
    hits.into_iter().map(|(url, _)| url).collect()
}

pub fn select(root: &str, china: bool, error: &str) -> anyhow::Result<()> {
    let file = format!("{root}{PATH}");
    let current = std::fs::read_to_string(&file)?;
    let (urls, mut lines) = candidates(&current, china);
    let mut hits = vec![];
    for batch in urls.chunks(8).take(3) {
        for (url, ms) in measure(batch) {
            crate::disk::log(format!(
                "镜像测速 {} · core.db {ms} ms\n",
                url.split('/').nth(2).unwrap_or("")
            ));
            hits.push((url, ms));
        }
        if hits
            .iter()
            .filter(|(u, _)| !error.contains(u.split('/').nth(2).unwrap_or("")))
            .count()
            >= 3
        {
            break;
        }
    }
    let ranked = rank(hits, error);
    anyhow::ensure!(
        !ranked.is_empty(),
        "镜像测速失败，未能从 {} 个 HTTPS 候选源下载有效 core.db，请检查网络或切换镜像设置",
        urls.len().min(24)
    );
    let selected = &ranked[..ranked.len().min(5)];
    crate::disk::log(format!(
        "当前镜像顺序：{}\n",
        selected
            .iter()
            .filter_map(|u| u.split('/').nth(2))
            .collect::<Vec<_>>()
            .join(" → ")
    ));
    for url in selected {
        lines.push(format!("Server = {url}"));
    }
    for url in urls {
        if !selected.contains(&url) {
            lines.push(format!("{PARKED}Server = {url}"));
        }
    }
    let new = lines.join("\n") + "\n";
    if new != current {
        crate::system::write_system_file(root, PATH, &new)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn priority() {
        let hits = vec![
            ("https://slow/x".into(), 300),
            ("https://bad/x".into(), 1),
            ("https://fast/x".into(), 20),
        ];
        assert_eq!(
            rank(hits, "无法从 bad : Connection timeout"),
            ["https://fast/x", "https://slow/x", "https://bad/x"]
        );
    }
    #[test]
    fn standby() {
        let (u,_)=candidates("# Server = https://disabled\n# elvara-standby Server = https://backup\nServer=https://backup\nServer = http://plain",false);
        assert_eq!(u, ["https://backup"]);
    }
    #[test]
    fn reject_html() {
        assert!(!valid(&vec![b'a'; 16384]));
        assert!(!valid(&[31, 139]));
    }
}
