// Copyright 2026 Graft Contributors
// SPDX-License-Identifier: Apache-2.0

fn main() {
    println!("cargo:rerun-if-changed=../../locales/en.yml");
    println!("cargo:rerun-if-changed=../../locales/zh-CN.yml");
}
