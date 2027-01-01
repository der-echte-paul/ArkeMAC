// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Keep vectors as vectors. Only change the root viewport, leaving paths,
//! gradients and text intact. Never resolve external references.
use super::{
    Dims, Mode,
    input::{Pixels, Source},
    invalid,
};
use image::metadata::Orientation;
use resvg::usvg::{self, roxmltree};
use std::{
    fs::File,
    io::{self, Read},
    ops::Range,
    path::Path,
};

pub(super) struct Drawing {
    data: String,
    dims: Dims,
    insert: usize,
    remove: Vec<Range<usize>>,
    has_view_box: bool,
}

pub(super) fn open(path: &Path) -> io::Result<Source> {
    const LIMIT: u64 = 8 * 1024 * 1024;
    let mut data = String::new();
    File::open(path)?
        .take(LIMIT + 1)
        .read_to_string(&mut data)?;
    if data.len() as u64 > LIMIT || data.matches('<').count() > 150_000 {
        return Err(invalid());
    }
    let doc = roxmltree::Document::parse(&data).map_err(|_err| invalid())?;
    let root = doc.root_element();
    if root.tag_name().name() != "svg" {
        return Err(invalid());
    }
    let mut options = usvg::Options::default();
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    let tree = usvg::Tree::from_xmltree(&doc, &options).map_err(|_err| invalid())?;
    let size = tree.size().to_int_size();
    let dims = (size.width(), size.height());
    let start = root.range().start;
    let insert = start
        + data[start..]
            .find([' ', '\n', '\t', '\r', '/', '>'])
            .ok_or_else(invalid)?;
    let remove = root
        .attributes()
        .filter(|a| {
            a.namespace().is_none()
                && matches!(a.name(), "width" | "height" | "preserveAspectRatio")
        })
        .map(|a| a.range())
        .collect();
    let has_view_box = root.has_attribute("viewBox");
    Source::new(
        dims,
        Orientation::NoTransforms,
        Pixels::Vector(Drawing {
            data,
            dims,
            insert,
            remove,
            has_view_box,
        }),
    )
}

impl Drawing {
    pub(super) fn resize(mut self, mode: Mode, (x, y): Dims) -> String {
        for range in self.remove.into_iter().rev() {
            self.data.replace_range(range, "");
        }
        let (w, h) = self.dims;
        let view_box = if self.has_view_box {
            String::new()
        } else {
            format!(r#" viewBox="0 0 {w} {h}""#)
        };
        let aspect = match mode {
            Mode::Fit => "xMidYMid meet",
            Mode::Fill => "xMidYMid slice",
            Mode::Stretch => "none",
        };
        self.data.insert_str(
            self.insert,
            &format!(r#" width="{x}" height="{y}"{view_box} preserveAspectRatio="{aspect}""#),
        );
        self.data
    }
}
