// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0

/// Semantic parent used by HTML details/summary.
pub const GROUP_KIND: &str = "day.piece.disclosure.group";
pub const KIND: &str = "day.piece.disclosure";

/// The native header. Day lays out the disclosed pieces immediately below it.
pub struct DisclosureProps {
    pub title: String,
    pub expanded: bool,
    /// A section in a list of peer disclosures.
    pub grouped: bool,
}

pub enum DisclosurePatch {
    Title(String),
    Expanded(bool),
}
