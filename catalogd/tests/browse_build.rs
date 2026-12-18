//! Rebuilds the browse page script and checks it matches the committed file.
//!
//! `npm ci` needs Node.js, which the catalogd GitHub runner already has.
//! The test does not change `catalogd/browse/dist/app.js`; `tsc` writes to a
//! temporary directory.

use std::path::Path;
use std::process::Command;

#[test]
fn browse_page_script_builds() {
    let browse = Path::new(env!("CARGO_MANIFEST_DIR")).join("browse");
    let npm = Command::new("npm")
        .args(["ci", "--ignore-scripts"])
        .current_dir(&browse)
        .output()
        .expect("npm is installed");
    assert!(
        npm.status.success(),
        "npm ci failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&npm.stdout),
        String::from_utf8_lossy(&npm.stderr),
    );

    let out_dir = tempfile::tempdir().expect("temp dir");
    let tsc = Command::new("node")
        .arg(browse.join("node_modules/typescript/lib/tsc.js"))
        .args(["--pretty", "false", "--outDir"])
        .arg(out_dir.path())
        .current_dir(&browse)
        .output()
        .expect("node can run tsc");
    assert!(
        tsc.status.success(),
        "tsc failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&tsc.stdout),
        String::from_utf8_lossy(&tsc.stderr),
    );

    let built = std::fs::read(out_dir.path().join("app.js")).expect("tsc writes app.js");
    let committed = std::fs::read(browse.join("dist/app.js")).expect("committed dist/app.js");
    assert_eq!(
        built, committed,
        "catalogd/browse/dist/app.js does not match tsc output; run npm run build in catalogd/browse"
    );
}
