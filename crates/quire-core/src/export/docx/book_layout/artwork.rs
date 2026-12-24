//! The pictures that a layout adds around the manuscript: page artwork and ornaments.

use super::super::{DocxBuildCtx, Drawing, MM_TO_EMU};
use super::styles::{self, Generated, Space};
use crate::diagnostics::StructuredWarning;
use crate::error::SessionError;
use crate::images::{ImageRole, body_width_mm, fit_contain_f64, printable_asset};
use crate::model::{AssetId, ChapterHeadingOrnamentPosition, ImageRotation, NodeId, TitleOrnament};

/// A picture of the layout that is in the file, and the box it is contained in: as wide as the
/// text and this high.
#[derive(Clone, Copy)]
pub(super) struct Art {
    /// Its place in `DocxBuildCtx::media`.
    media: usize,
    pub(super) height_mm: f64,
    /// The strength it is faded to.
    opacity: Option<f64>,
}

/// An ornament that is in the file.
pub(super) struct Ornament {
    pub(super) art: Art,
    pub(super) position: ChapterHeadingOrnamentPosition,
}

impl DocxBuildCtx<'_> {
    /// Puts a picture of the layout in the file. `None` when print could not load it either: the
    /// page then falls back to its words, ornament and rule, and a warning names the picture once.
    pub(super) fn layout_art(
        &mut self,
        role: ImageRole,
        asset: &AssetId,
        node: Option<NodeId>,
        height_mm: f64,
    ) -> Result<Option<Art>, SessionError> {
        let (work, project) = (self.work, self.project);
        match printable_asset(asset, &work.assets, &project.custom_assets) {
            Ok((stored, _)) => {
                let media = self.register_asset(asset, Some(stored))?;
                Ok(media.map(|media| Art {
                    media,
                    height_mm,
                    opacity: None,
                }))
            }
            Err(reason) => {
                if self.unreadable_layout_assets.insert(asset.clone()) {
                    self.omitted_images
                        .push(StructuredWarning::unreadable_layout_asset(
                            role,
                            asset.0.clone(),
                            None,
                            node.map(|id| id.0),
                            reason,
                        ));
                }
                Ok(None)
            }
        }
    }

    pub(super) fn ornament(
        &mut self,
        ornament: Option<TitleOrnament<'_>>,
    ) -> Result<Option<Ornament>, SessionError> {
        let Some(ornament) = ornament else {
            return Ok(None);
        };
        let art = self.layout_art(ornament.role, ornament.asset, None, ornament.height_mm)?;
        Ok(art.map(|art| Ornament {
            art: Art {
                opacity: ornament.fade(),
                ..art
            },
            position: ornament.position,
        }))
    }

    /// Writes `art` in a paragraph of its own.
    pub(super) fn emit_art(&mut self, art: Art, space: Space) -> Result<(), SessionError> {
        let entry = &self.media[art.media];
        let (w_mm, h_mm) = fit_contain_f64(
            entry.width_emu as f64,
            entry.height_emu as f64,
            body_width_mm(self.layout),
            art.height_mm,
        );
        let emu = |mm: f64| (mm * MM_TO_EMU).round().max(1.0) as i64;
        let size = (emu(w_mm), emu(h_mm));
        let drawing = self.inline_drawing_xml(&Drawing {
            media: art.media,
            cx: size.0,
            cy: size.1,
            room: size,
            alt: "",
            opacity: art.opacity,
            rotation: ImageRotation::Deg0,
            crop: [0.0; 4],
        });
        self.emit_generated_runs(
            &Generated {
                style: styles::ART,
                space,
                ..Generated::default()
            },
            &format!("<w:r>{drawing}</w:r>"),
        )
    }
}
