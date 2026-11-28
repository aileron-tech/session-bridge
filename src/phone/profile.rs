//! The iOS configuration profile that carries the bridge's phone root
//! certificate (REQ-036). Pure. The profile is unsigned; the user compares
//! the certificate fingerprint iOS shows with the one on the admin page.
use data_encoding::BASE64;
use uuid::Uuid;

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Text for HTML, also inside a double-quoted attribute.
fn escape_html(text: &str) -> String {
    escape(text).replace('"', "&quot;")
}

/// Whether the User-Agent is an iPhone or iPad browser other than Safari,
/// which cannot install a profile: the page then shows the "copy into
/// Safari" section first. It only reorders the page.
pub fn other_browser_first(user_agent: &str) -> bool {
    let ios = user_agent.contains("iPhone") || user_agent.contains("iPad");
    let other = ["CriOS", "FxiOS", "EdgiOS", "OPiOS", "GSA/"]
        .iter()
        .any(|token| user_agent.contains(token));
    ios && (other || !user_agent.contains("Safari/"))
}

/// The download port's `/install` page (REQ-036): iOS installs a profile
/// only from Safari, so it links the profile for Safari and shows its
/// address to copy into Safari from any other browser. Served over plain
/// HTTP, so it never shows the fingerprint (only the laptop screen vouches
/// for it), and it has no script. `host` is the bridge's `.local` name;
/// `profile_url` the direct profile address.
pub fn install_page(host: &str, profile_url: &str, other_first: bool) -> String {
    let host = escape_html(host);
    let profile_url = escape_html(profile_url);
    let safari = r#"
    <section class="card" aria-labelledby="in-safari">
      <h2 id="in-safari">In Safari</h2>
      <a class="install" href="/bridge.mobileconfig">Install in Safari</a>
      <p class="hint">Safari asks to allow a configuration profile: tap Allow, then Close.</p>
    </section>"#;
    let other = format!(
        r#"
    <section class="card" aria-labelledby="in-other">
      <h2 id="in-other">In Chrome or another browser</h2>
      <p>iPhone installs profiles only from Safari. Copy this link, open Safari, paste it in the address bar and go.</p>
      <label for="profile-link">Profile link</label>
      <input class="link" id="profile-link" readonly value="{profile_url}" aria-describedby="copy-hint">
      <p class="hint" id="copy-hint">Touch and hold the link, then tap Select All and Copy.</p>
    </section>"#
    );
    let sections = if other_first {
        format!("{other}{safari}")
    } else {
        format!("{safari}{other}")
    };
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
  <meta name="color-scheme" content="light dark">
  <title>Trust session-bridge on this iPhone</title>
  <link rel="stylesheet" href="install.css">
</head>
<body>
<main>
  <h1>Trust session-bridge on this iPhone</h1>
  <p class="lead">Install a profile once, so this phone can open the session-bridge app on {host} over HTTPS.</p>
  {sections}
  <section class="card" aria-labelledby="in-settings">
    <h2 id="in-settings">Then, in Settings</h2>
    <ol>
      <li>First remove any session-bridge phone app profile already installed: <span class="path">Settings &gt; General &gt; VPN &amp; Device Management</span>, under <span class="path">Configuration Profiles</span>, tap it, then <span class="path">Remove Profile</span>. Keep the one under <span class="path">Downloaded Profile</span>.</li>
      <li>Tap <span class="path">Profile Downloaded</span> near the top (or <span class="path">General &gt; VPN &amp; Device Management</span>), then Install, and enter your passcode.</li>
      <li>Before the last Install, tap <span class="path">More Details</span> and the certificate. Compare the fingerprint iOS shows with the laptop screen (admin page, Peers, Phone access). Install only if they match.</li>
      <li>Go to <span class="path">General &gt; About &gt; Certificate Trust Settings</span> and turn on the certificate named <span class="path">session-bridge phone CA</span>. Tap Continue.</li>
    </ol>
  </section>
  <section class="card" aria-labelledby="open-app">
    <h2 id="open-app">Open the app</h2>
    <p>On the laptop, choose Pair a phone and scan the code. It opens in your default browser: Safari and Chrome both work now.</p>
    <p>Before you pair, add the page to the Home Screen (Share, then Add to Home Screen; in Chrome, Share is in the address bar), and pair inside the app.</p>
  </section>
  <p class="hint">This page comes over plain HTTP, so it never shows the fingerprint: only the laptop screen can vouch for it.</p>
</main>
</body>
</html>
"#
    )
}

/// A `.mobileconfig` with one certificate payload for `host`. The UUIDs are
/// derived from the certificate, so the same certificate gives the same
/// profile and installing it again replaces it.
pub fn mobileconfig(cert_der: &[u8], host: &str) -> String {
    let profile = Uuid::new_v5(&Uuid::NAMESPACE_OID, cert_der);
    let payload = Uuid::new_v5(&profile, b"certificate");
    let host = escape(host);
    let data = BASE64.encode(cert_der);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>PayloadContent</key>
  <array>
    <dict>
      <key>PayloadCertificateFileName</key>
      <string>{host}.cer</string>
      <key>PayloadContent</key>
      <data>{data}</data>
      <key>PayloadDescription</key>
      <string>Lets this phone trust the session-bridge phone app on {host}.</string>
      <key>PayloadDisplayName</key>
      <string>{host}</string>
      <key>PayloadIdentifier</key>
      <string>local.session-bridge.phone.{payload}</string>
      <key>PayloadType</key>
      <string>com.apple.security.root</string>
      <key>PayloadUUID</key>
      <string>{payload}</string>
      <key>PayloadVersion</key>
      <integer>1</integer>
    </dict>
  </array>
  <key>PayloadDescription</key>
  <string>Compare the certificate fingerprint with the one on the session-bridge admin page before you trust it.</string>
  <key>PayloadDisplayName</key>
  <string>session-bridge phone app ({host})</string>
  <key>PayloadIdentifier</key>
  <string>local.session-bridge.phone.{profile}</string>
  <key>PayloadRemovalDisallowed</key>
  <false/>
  <key>PayloadType</key>
  <string>Configuration</string>
  <key>PayloadUUID</key>
  <string>{profile}</string>
  <key>PayloadVersion</key>
  <integer>1</integer>
</dict>
</plist>
"#
    )
}
