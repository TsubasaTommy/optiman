//! macOS side of 「PNG でコピー」「JPEG でコピー」: the pasteboard, and two Quick Actions in
//! `~/Library/Services` that Finder shows when a .jxl file is right-clicked.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSPasteboard, NSPasteboardItem};
use objc2_foundation::{NSArray, NSData, NSString, NSURL};

use super::paths::home_dir;
use crate::app::ui_text as text;
use crate::image::ExportFormat;
use crate::jxl::Decoded;

const QUICK_ACTIONS: [(ExportFormat, &str); 2] =
    [(ExportFormat::Png, text::COPY_PNG), (ExportFormat::Jpeg, text::COPY_JPEG)];

/// The image data (`public.png` / `public.jpeg`) and a file URL to `file`, in one pasteboard item.
pub fn put_on_clipboard(_image: &Decoded, bytes: &[u8], format: ExportFormat, file: &Path) -> Result<()> {
    let image_type = match format {
        ExportFormat::Png => "public.png",
        ExportFormat::Jpeg => "public.jpeg",
    };
    let url = NSURL::fileURLWithPath(&NSString::from_str(&file.to_string_lossy()));
    let url = url.absoluteString().context("ファイルの URL を作れません")?;
    let item = NSPasteboardItem::new();
    let stored = item.setData_forType(&NSData::with_bytes(bytes), &NSString::from_str(image_type))
        && item.setString_forType(&url, &NSString::from_str("public.file-url"));
    let pasteboard = NSPasteboard::generalPasteboard();
    pasteboard.clearContents();
    let items = NSArray::from_retained_slice(&[ProtocolObject::from_retained(item)]);
    if !stored || !pasteboard.writeObjects(&items) {
        bail!("クリップボードに書き込めません");
    }
    // Reading back waits for the pasteboard server to take everything: exiting right after
    // writing loses the file URL.
    if pasteboard.stringForType(&NSString::from_str("public.file-url")).is_none() {
        bail!("クリップボードに書き込めません");
    }
    Ok(())
}

fn workflow_path(title: &str) -> PathBuf {
    home_dir().join("Library/Services").join(format!("{} {title}.workflow", crate::DISPLAY_NAME))
}

/// Writes (or rewrites) the Quick Actions for `exe` and refreshes the Services menu.
pub fn install_menu(exe: &Path) -> Result<()> {
    let mut changed = false;
    for (format, title) in QUICK_ACTIONS {
        let contents = workflow_path(title).join("Contents");
        let files = [("Info.plist", info_plist(title)), ("document.wflow", document(exe, format))];
        if files.iter().all(|(name, text)| fs::read_to_string(contents.join(name)).is_ok_and(|t| &t == text)) {
            continue;
        }
        fs::create_dir_all(&contents).with_context(|| format!("作成できません: {}", contents.display()))?;
        for (name, text) in files {
            fs::write(contents.join(name), text)?;
        }
        changed = true;
    }
    if changed {
        refresh_services();
    }
    Ok(())
}

pub fn remove_menu() -> Result<()> {
    let mut changed = false;
    for (_, title) in QUICK_ACTIONS {
        let path = workflow_path(title);
        if path.exists() {
            fs::remove_dir_all(&path).with_context(|| format!("削除できません: {}", path.display()))?;
            changed = true;
        }
    }
    if changed {
        refresh_services();
    }
    Ok(())
}

fn refresh_services() {
    let _ = Command::new("/System/Library/CoreServices/pbs")
        .arg("-update")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Offered for JPEG XL files (macOS 14 and later know the type) in Finder's Quick Actions.
fn info_plist(title: &str) -> String {
    let title = xml_escape(title);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>NSServices</key>
	<array>
		<dict>
			<key>NSMenuItem</key>
			<dict>
				<key>default</key>
				<string>{title}</string>
			</dict>
			<key>NSMessage</key>
			<string>runWorkflowAsService</string>
			<key>NSRequiredContext</key>
			<dict>
				<key>NSApplicationIdentifier</key>
				<string>com.apple.finder</string>
			</dict>
			<key>NSSendFileTypes</key>
			<array>
				<string>public.jpeg-xl</string>
			</array>
		</dict>
	</array>
</dict>
</plist>
"#
    )
}

/// An Automator workflow with one "Run Shell Script" action that passes the file to
/// `optiman copy` (errors show in a dialog).
fn document(exe: &Path, format: ExportFormat) -> String {
    let exe = exe.to_string_lossy().replace('\'', r"'\''");
    let format = match format {
        ExportFormat::Png => "png",
        ExportFormat::Jpeg => "jpeg",
    };
    let script = xml_escape(&format!("exec '{exe}' copy --format {format} --dialog \"$1\""));
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>AMApplicationBuild</key>
	<string>528</string>
	<key>AMApplicationVersion</key>
	<string>2.10</string>
	<key>AMDocumentVersion</key>
	<string>2</string>
	<key>actions</key>
	<array>
		<dict>
			<key>action</key>
			<dict>
				<key>AMAccepts</key>
				<dict>
					<key>Container</key>
					<string>List</string>
					<key>Optional</key>
					<true/>
					<key>Types</key>
					<array>
						<string>com.apple.cocoa.string</string>
					</array>
				</dict>
				<key>AMActionVersion</key>
				<string>2.0.3</string>
				<key>AMApplication</key>
				<array>
					<string>Automator</string>
				</array>
				<key>AMParameterProperties</key>
				<dict>
					<key>COMMAND_STRING</key>
					<dict/>
					<key>CheckedForUserDefaultShell</key>
					<dict/>
					<key>inputMethod</key>
					<dict/>
					<key>shell</key>
					<dict/>
					<key>source</key>
					<dict/>
				</dict>
				<key>AMProvides</key>
				<dict>
					<key>Container</key>
					<string>List</string>
					<key>Types</key>
					<array>
						<string>com.apple.cocoa.string</string>
					</array>
				</dict>
				<key>ActionBundlePath</key>
				<string>/System/Library/Automator/Run Shell Script.action</string>
				<key>ActionName</key>
				<string>Run Shell Script</string>
				<key>ActionParameters</key>
				<dict>
					<key>COMMAND_STRING</key>
					<string>{script}</string>
					<key>CheckedForUserDefaultShell</key>
					<true/>
					<key>inputMethod</key>
					<integer>1</integer>
					<key>shell</key>
					<string>/bin/sh</string>
					<key>source</key>
					<string></string>
				</dict>
				<key>BundleIdentifier</key>
				<string>com.apple.RunShellScript</string>
				<key>CFBundleVersion</key>
				<string>2.0.3</string>
				<key>CanShowSelectedItemsWhenRun</key>
				<false/>
				<key>CanShowWhenRun</key>
				<true/>
				<key>Category</key>
				<array>
					<string>AMCategoryUtilities</string>
				</array>
				<key>Class Name</key>
				<string>RunShellScriptAction</string>
				<key>InputUUID</key>
				<string>5B7C7D2E-1F38-4E0A-9C61-2B8E3A0F4D11</string>
				<key>Keywords</key>
				<array>
					<string>Shell</string>
					<string>Script</string>
				</array>
				<key>OutputUUID</key>
				<string>8E2A6C40-7D19-4B5F-A3E8-6C0D9B1F2A22</string>
				<key>UUID</key>
				<string>C3F1E5A9-2B4D-4C8E-9F70-1A6B5D3E7C33</string>
				<key>UnlocalizedApplications</key>
				<array>
					<string>Automator</string>
				</array>
				<key>arguments</key>
				<dict/>
			</dict>
		</dict>
	</array>
	<key>connectors</key>
	<dict/>
	<key>workflowMetaData</key>
	<dict>
		<key>serviceApplicationBundleID</key>
		<string>com.apple.finder</string>
		<key>serviceInputTypeIdentifier</key>
		<string>com.apple.Automator.fileSystemObject</string>
		<key>serviceOutputTypeIdentifier</key>
		<string>com.apple.Automator.nothing</string>
		<key>serviceProcessesInput</key>
		<integer>0</integer>
		<key>workflowTypeIdentifier</key>
		<string>com.apple.Automator.servicesMenu</string>
	</dict>
</dict>
</plist>
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_action_runs_the_copy_command_for_jpeg_xl() {
        let doc = document(Path::new("/opt/home brew/bin/opti'man"), ExportFormat::Jpeg);
        assert!(doc.contains(r#"exec '/opt/home brew/bin/opti'\''man' copy --format jpeg --dialog "$1""#));
        assert!(info_plist(text::COPY_PNG).contains("<string>public.jpeg-xl</string>"));
    }
}
