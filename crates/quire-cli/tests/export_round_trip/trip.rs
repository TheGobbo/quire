//! One trip out of Quire and back: export a project to a file, import that file as a new book.

use quire_core::archive::{export_project_archive, import_project_archive};
use quire_core::command::{CoreCommand, CoreOutput};
use quire_core::diagnostics::StructuredWarning;
use quire_core::export::{ExportManuscriptArgs, ExportManuscriptFormat};
use quire_core::importer::ImporterRegistry;
use quire_core::model::Project;
use quire_core::session::QuireSession;
use quire_import_docx::DocxImporter;
use quire_import_epub::{EpubImporter, HtmlImporter};

/// The importers the CLI and the browser worker register, in the same order.
pub fn registry() -> ImporterRegistry {
    ImporterRegistry::new()
        .with_importer(EpubImporter)
        .with_importer(DocxImporter)
        .with_importer(HtmlImporter)
        .with_builtin_text_importers()
}

/// A file type a book can leave Quire as and come back from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Download a Copy: the whole project, settings included.
    Quire,
    Epub,
    Docx,
    /// A Word file laid out as the printed book, with pages and running heads that Quire makes.
    /// It holds the same manuscript as `Docx`.
    DocxBook,
    Markdown,
}

impl Format {
    pub const ALL: [Format; 5] = [
        Format::Quire,
        Format::Epub,
        Format::Docx,
        Format::DocxBook,
        Format::Markdown,
    ];
    pub const MANUSCRIPT: [Format; 4] = [
        Format::Epub,
        Format::Docx,
        Format::DocxBook,
        Format::Markdown,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Format::Quire => "quire",
            Format::Epub => "epub",
            Format::Docx => "docx",
            Format::DocxBook => "docx book",
            Format::Markdown => "md",
        }
    }

    fn manuscript_format(self) -> Option<ExportManuscriptFormat> {
        match self {
            Format::Quire => None,
            Format::Epub => Some(ExportManuscriptFormat::Epub),
            Format::Docx | Format::DocxBook => Some(ExportManuscriptFormat::Docx),
            Format::Markdown => Some(ExportManuscriptFormat::Markdown),
        }
    }
}

/// Which chapters a manuscript export writes: the dialog's "Include excluded chapters" option.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chapters {
    /// The default: chapters left out of print stay out of the file.
    Printed,
    /// Every chapter, including those left out of print.
    All,
}

/// The file an export wrote and the warnings the user saw with it.
pub struct Exported {
    pub bytes: Vec<u8>,
    pub filename: String,
    pub warnings: Vec<StructuredWarning>,
}

/// Opens `project` in a fresh session, as the Studio does after loading a book.
pub fn open(project: &Project) -> QuireSession {
    let mut session = QuireSession::new();
    let archive = export_project_archive(project).expect("write .quire");
    session.load_project_archive(&archive).expect("open .quire");
    session
}

/// Exports `project` with the Studio's default options, apart from `chapters`.
pub fn export(project: &Project, format: Format, chapters: Chapters) -> Exported {
    let Some(manuscript) = format.manuscript_format() else {
        return Exported {
            bytes: export_project_archive(project).expect("write .quire"),
            filename: "book.quire".into(),
            warnings: Vec::new(),
        };
    };
    let mut args = ExportManuscriptArgs::new(manuscript);
    args.include_excluded = chapters == Chapters::All;
    args.include_book_layout = format == Format::DocxBook;
    let mut session = open(project);
    match session
        .execute(CoreCommand::ExportManuscript(args))
        .unwrap_or_else(|e| panic!("export {}: {e}", format.name()))
    {
        CoreOutput::ManuscriptExported {
            bytes,
            filename_ext,
            structured_warnings,
            ..
        } => Exported {
            bytes,
            filename: format!("book.{filename_ext}"),
            warnings: structured_warnings,
        },
        _ => panic!("export {} returned another output", format.name()),
    }
}

/// Imports an exported file as a new book, as dropping it on the Welcome screen does.
pub fn import(file: &Exported) -> Project {
    if file.filename.ends_with(".quire") {
        return import_project_archive(&file.bytes).expect("read .quire");
    }
    let mut session = QuireSession::new();
    session
        .import_with_registry(&registry(), Some(&file.filename), file.bytes.clone())
        .unwrap_or_else(|e| panic!("import {}: {e}", file.filename));
    session.project().expect("imported project").clone()
}

/// A book after one or more trips, with every warning the exports showed on the way.
pub struct Trip {
    pub project: Project,
    pub warnings: Vec<StructuredWarning>,
}

/// Sends `project` through each format in turn.
pub fn chain(project: &Project, formats: &[Format], chapters: Chapters) -> Trip {
    let mut project = project.clone();
    let mut warnings = Vec::new();
    for &format in formats {
        let file = export(&project, format, chapters);
        warnings.extend(file.warnings.iter().cloned());
        project = import(&file);
    }
    Trip { project, warnings }
}
