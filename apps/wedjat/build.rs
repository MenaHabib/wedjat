// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Puts the icon into the Windows program.

fn main() {
    println!("cargo:rerun-if-changed=../../assets/icon/wedjat.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    let icon =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/icon/wedjat.ico");
    let list = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("set by Cargo"))
        .join("icon.rc");
    let path = icon.display().to_string().replace('\\', "/");
    std::fs::write(&list, format!("1 ICON \"{path}\"\n")).expect("cannot write icon.rc");
    embed_resource::compile(&list, embed_resource::NONE)
        .manifest_optional()
        .expect("cannot add the icon");
}
