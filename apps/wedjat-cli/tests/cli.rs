// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! End-to-end tests of the console tool.

use assert_cmd::Command;
use predicates::prelude::*;
use std::path::Path;

fn tree() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    std::fs::create_dir_all(p.join("docs")).unwrap();
    std::fs::write(p.join("docs/a.txt"), "alpha\nRiver of Delta\nomega\n").unwrap();
    std::fs::write(p.join("docs/b.md"), "nothing here\n").unwrap();
    std::fs::write(p.join("main.rs"), "fn main() {}\n").unwrap();
    dir
}

fn cmd(dir: &Path) -> Command {
    let mut c = Command::cargo_bin("wedjat-cli").unwrap();
    c.current_dir(dir);
    c
}

#[test]
fn version_and_help() {
    let t = tree();
    cmd(t.path())
        .arg("--version")
        .assert()
        .success()
        .stdout(predicate::str::starts_with("Wedjat "));
    cmd(t.path())
        .arg("-h")
        .assert()
        .success()
        .stdout(predicate::str::contains("Exit status"));
}

#[test]
fn name_search_lists_paths() {
    let t = tree();
    cmd(t.path())
        .args([".", "-n", "*.txt;*.rs"])
        .assert()
        .success()
        .stdout(predicate::str::contains("a.txt"))
        .stdout(predicate::str::contains("main.rs"))
        .stdout(predicate::str::contains("b.md").not());
}

#[test]
fn content_search_with_lines_and_context() {
    let t = tree();
    cmd(t.path())
        .args(["-t", "river AND delta", "-C", "1"])
        .assert()
        .success()
        .stdout(predicate::str::contains("       2: River of Delta"))
        .stdout(predicate::str::contains("       1- alpha"))
        .stdout(predicate::str::contains("       3- omega"));
}

#[test]
fn nothing_found_exits_1_and_errors_exit_2() {
    let t = tree();
    cmd(t.path()).args(["-t", "zebra"]).assert().code(1);
    cmd(t.path()).args(["-t", "(oops"]).assert().code(2);
    cmd(t.path()).args(["--bogus"]).assert().code(2);
}

#[test]
fn csv_output_to_file() {
    let t = tree();
    let out = t.path().join("out.csv");
    cmd(t.path())
        .args(["-t", "river", "-f", "csv", "-l", "-o"])
        .arg(&out)
        .assert()
        .success();
    let csv = std::fs::read_to_string(&out).unwrap();
    assert!(csv.starts_with("Name,Folder,Size,Modified,Hits,Line,Text\n"));
    assert!(csv.contains("a.txt,"));
    assert!(csv.contains(",2,River of Delta"));
    cmd(t.path())
        .args(["-t", "fn", "-f", "csv", "--append", "-o"])
        .arg(&out)
        .assert()
        .success();
    let appended = std::fs::read_to_string(&out).unwrap();
    assert!(appended.len() > csv.len());
}

#[test]
fn xml_output_and_case_switch() {
    let t = tree();
    cmd(t.path())
        .args(["-t", "river", "--text-case", "-f", "xml"])
        .assert()
        .code(1);
    cmd(t.path())
        .args(["-t", "River", "--text-case", "-f", "xml", "-l"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "<line number=\"2\">River of Delta</line>",
        ))
        .stdout(predicate::str::contains("</wedjat-results>"));
}

#[test]
fn excluded_folders_and_no_subfolders() {
    let t = tree();
    cmd(t.path())
        .args([".", "skip:docs", "-n", "*.txt"])
        .assert()
        .code(1);
    cmd(t.path())
        .args(["-n", "*.txt", "--no-recurse"])
        .assert()
        .code(1);
}
