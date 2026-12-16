// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Lantern Link contributors
//! The `lantern-link` program. All of it lives in the library (src/lib.rs),
//! so the tests use the same code.

fn main() {
    std::process::exit(lantern_link_app::run());
}
