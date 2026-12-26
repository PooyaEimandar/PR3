//! Domain rules shared by the native research host and the browser Wasm host.
pub(crate) fn host_within(host: &str, allowed: &str) -> bool {
    host == allowed || host.strip_suffix(allowed).is_some_and(|s| s.ends_with('.'))
}

pub(crate) fn parse_hosts(text: &str) -> Result<Vec<String>, String> {
    let mut hosts = Vec::new();
    // The mark that ends the user's sentence is not part of the last domain.
    let text = text.trim_end();
    let text = text.strip_suffix(['.', '!', '?']).unwrap_or(text);
    for value in text.split(',').map(str::trim) {
        // Domains, not paths, query strings, credentials, IP addresses or wildcards.
        if value.is_empty()
            || value.len() > 253
            || !value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        {
            return Err("Sources only: needs 1–4 comma-separated website domains, such as sqlite.org, docs.example.org.".into());
        }
        let host = value.to_ascii_lowercase();
        if !host.contains('.')
            || host.ends_with('.')
            || host
                .split('.')
                .any(|p| p.is_empty() || p.len() > 63 || p.starts_with('-') || p.ends_with('-'))
            || host.parse::<std::net::IpAddr>().is_ok()
        {
            return Err("Choose website domains, not IP addresses or local hostnames.".into());
        }
        if !hosts.contains(&host) {
            hosts.push(host);
        }
    }
    if hosts.len() > 4 {
        return Err("Choose at most four source websites.".into());
    }
    Ok(hosts)
}

pub(crate) fn intersect_hosts(current: &[String], requested: &[String]) -> Vec<String> {
    let mut hosts = Vec::new();
    for a in current {
        for b in requested {
            let narrower = if host_within(a, b) {
                Some(a)
            } else if host_within(b, a) {
                Some(b)
            } else {
                None
            };
            if let Some(host) = narrower
                && !hosts.contains(host)
            {
                hosts.push(host.clone());
            }
        }
    }
    hosts
}
