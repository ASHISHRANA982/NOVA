//! Browse phones / cameras (MTP) inside the app, through the Windows Shell (PowerShell).
//! Paths look like  mtp:\<Device>\<Storage>\<Folder>
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::fsops::FileItem;

pub fn is_mtp(p: &Path) -> bool {
    p.to_string_lossy().starts_with("mtp:")
}

pub fn components(p: &Path) -> Vec<String> {
    p.to_string_lossy()
        .trim_start_matches("mtp:")
        .split(['\\', '/'])
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

pub fn build(comps: &[String]) -> PathBuf {
    let mut s = String::from("mtp:");
    for c in comps {
        s.push('\\');
        s.push_str(c);
    }
    PathBuf::from(s)
}

pub fn parent(p: &Path) -> Option<PathBuf> {
    let mut c = components(p);
    if c.is_empty() {
        return None;
    }
    c.pop();
    if c.is_empty() {
        None
    } else {
        Some(build(&c))
    }
}

const PRELUDE: &str = r#"
$ErrorActionPreference='Stop'; [Console]::OutputEncoding=[Text.Encoding]::UTF8
$sh=New-Object -ComObject Shell.Application
$f=$sh.NameSpace(17)
$parts=@(); if($env:AE_PATH){ $parts=$env:AE_PATH -split '\|' }
foreach($n in $parts){ $it=$null; foreach($x in $f.Items()){ if($x.Name -eq $n){$it=$x;break} }; if(-not $it){ throw "Not found: $n" }; $f=$it.GetFolder }
"#;

#[cfg(windows)]
fn ps(script: &str, env: &[(&str, String)]) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    let mut c = std::process::Command::new("powershell");
    c.args(["-NoProfile", "-NonInteractive", "-Command", script]).creation_flags(0x0800_0000);
    for (k, v) in env {
        c.env(k, v);
    }
    let o = c.output().map_err(|e| e.to_string())?;
    if !o.status.success() {
        let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
        return Err(if err.is_empty() { "Phone request failed".into() } else { err });
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

#[cfg(not(windows))]
fn ps(_script: &str, _env: &[(&str, String)]) -> Result<String, String> {
    Err("Phones are supported on Windows only".into())
}

/// Phones currently connected (names as Windows shows them under This PC).
pub fn devices() -> Vec<String> {
    let s = "[Console]::OutputEncoding=[Text.Encoding]::UTF8; $sh=New-Object -ComObject Shell.Application; foreach($x in $sh.NameSpace(17).Items()){ if((-not $x.IsFileSystem) -and ($x.Path -like '*usb#*')){ $x.Name } }";
    ps(s, &[]).map(|o| o.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()).unwrap_or_default()
}

pub fn list(dir: &Path) -> Result<Vec<FileItem>, String> {
    let comps = components(dir);
    let script = format!(
        "{PRELUDE}\nforeach($x in $f.Items()){{ $n=$x.ExtendedProperty('System.FileName'); if(-not $n){{$n=$x.Name}}; \"{{0}}`t{{1}}`t{{2}}`t{{3}}`t{{4}}\" -f $x.Name,$n,[int]$x.IsFolder,$x.Size,$x.ModifyDate.ToString('s') }}"
    );
    let out = ps(&script, &[("AE_PATH", comps.join("|"))])?;
    let mut v = Vec::new();
    for line in out.lines() {
        let c: Vec<&str> = line.split('\t').collect();
        if c.len() < 5 {
            continue;
        }
        let is_dir = c[2].trim() == "1";
        let size = c[3].trim().parse::<u64>().unwrap_or(0);
        let modified = chrono::NaiveDateTime::parse_from_str(c[4].trim(), "%Y-%m-%dT%H:%M:%S")
            .ok()
            .and_then(|d| {
                use chrono::TimeZone;
                chrono::Local.from_local_datetime(&d).single()
            })
            .map(SystemTime::from);
        let real = c[1].to_string();
        let mut sub = comps.clone();
        sub.push(c[0].to_string());
        v.push(FileItem {
            ext: if is_dir { String::new() } else { crate::util::ext_of(&real) },
            name: real,
            path: build(&sub),
            is_dir,
            size: if is_dir { 0 } else { size },
            modified,
            hidden: false,
            depth: 0,
        });
    }
    Ok(v)
}

/// Copy one phone item into a local folder (waits until the copy finishes).
pub fn copy_from(item: &Path, dest_dir: &Path) -> Result<(), String> {
    let mut comps = components(item);
    let name = comps.pop().ok_or("Bad path")?;
    let script = format!(
        "{PRELUDE}\n$it=$null; foreach($x in $f.Items()){{ if($x.Name -eq $env:AE_NAME){{$it=$x;break}} }}; if(-not $it){{ throw 'Item not found on the phone' }}\n\
         $real=$it.ExtendedProperty('System.FileName'); if(-not $real){{$real=$it.Name}}\n\
         $d=$sh.NameSpace($env:AE_DEST); if(-not $d){{ throw 'Destination folder not found' }}\n\
         $d.CopyHere($it,16)\n\
         $target=Join-Path $env:AE_DEST $real; $last=-1; $stable=0\n\
         for($i=0;$i -lt 1800;$i++){{ Start-Sleep -Milliseconds 700; if(Test-Path -LiteralPath $target){{ $sz=(Get-ChildItem -LiteralPath $target -Recurse -File -ErrorAction SilentlyContinue | Measure-Object Length -Sum).Sum; if($sz -eq $last){{$stable++}} else {{$stable=0;$last=$sz}}; if($stable -ge 3){{break}} }} }}"
    );
    ps(&script, &[("AE_PATH", comps.join("|")), ("AE_NAME", name), ("AE_DEST", dest_dir.to_string_lossy().into_owned())]).map(|_| ())
}

/// Copy a local file/folder into a phone folder.
pub fn copy_to(local: &Path, dest_dir: &Path) -> Result<(), String> {
    let comps = components(dest_dir);
    let script = format!("{PRELUDE}\n$f.CopyHere($env:AE_SRC,16)\nStart-Sleep -Seconds 2\n$name=Split-Path -Leaf $env:AE_SRC\nfor($i=0;$i -lt 1800;$i++){{ $found=$false; foreach($x in $f.Items()){{ $n=$x.ExtendedProperty('System.FileName'); if(-not $n){{$n=$x.Name}}; if($n -eq $name){{$found=$true;break}} }}; if($found){{ Start-Sleep -Seconds 2; break }}; Start-Sleep -Milliseconds 700 }}");
    ps(&script, &[("AE_PATH", comps.join("|")), ("AE_SRC", local.to_string_lossy().into_owned())]).map(|_| ())
}

pub fn delete(item: &Path) -> Result<(), String> {
    let mut comps = components(item);
    let name = comps.pop().ok_or("Bad path")?;
    let script = format!("{PRELUDE}\n$it=$null; foreach($x in $f.Items()){{ if($x.Name -eq $env:AE_NAME){{$it=$x;break}} }}; if(-not $it){{ throw 'Item not found' }}; $it.InvokeVerb('delete')");
    ps(&script, &[("AE_PATH", comps.join("|")), ("AE_NAME", name)]).map(|_| ())
}
