use serde_json::Value;

use quire_core::command::{
    CoreCommand, CoreOutput, EditTextCommand, GetVolumeSettingsArgs, InspectStructureArgs,
    OrganizeLiteraryCommand, PhysicalSplitsCommand, ReadChapterArgs, ReplaceTextArgs,
};
use quire_core::error::SessionError;
use quire_core::typeset::str_contains_cjk;

use crate::mcp::args::{
    AutoSplitBooksMcpArgs, DeleteBlocksMcpArgs, EditBlockMcpArgs, GroupNodesMcpArgs,
    HistoryMcpArgs, NodeRefMcpArgs, ReplaceTextMcpArgs, SetExplicitSplitsMcpArgs,
    SmartTypographyMcpArgs, SplitChapterMcpArgs, UpdateNodeMcpArgs,
};
use crate::mcp::validate::parse_args;
use crate::mcp::{McpServer, McpToolError, to_json};

// Avoid rescanning a large manuscript on ordinary paragraph edits. A split can
// introduce book and contents titles.
fn may_need_cjk_fonts(cmd: &CoreCommand) -> bool {
    match cmd {
        CoreCommand::EditText(
            EditTextCommand::EditBlock {
                new_text: Some(text),
                ..
            }
            | EditTextCommand::Replace(ReplaceTextArgs {
                replace: Some(text),
                ..
            }),
        )
        | CoreCommand::OrganizeLiterary(
            OrganizeLiteraryCommand::Group { title: text, .. }
            | OrganizeLiteraryCommand::Update {
                title: Some(text), ..
            },
        ) => str_contains_cjk(text),
        CoreCommand::ConfigureImage(args) => {
            args.spec.caption_override.is_some() || args.spec.occurrence_caption_overrides.is_some()
        }
        CoreCommand::SetPhysicalSplits(_)
        | CoreCommand::EditText(EditTextCommand::SmartTypography(_)) => true,
        _ => false,
    }
}

impl McpServer {
    pub(super) fn tool_inspect_structure(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: InspectStructureArgs = parse_args(args)?;
        self.run_json_command(CoreCommand::InspectStructure(parsed))
    }

    pub(super) fn tool_get_volume_settings(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: GetVolumeSettingsArgs = parse_args(args)?;
        self.run_json_command(CoreCommand::GetVolumeSettings(parsed))
    }

    pub(super) fn tool_group_nodes(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: GroupNodesMcpArgs = parse_args(args)?;
        self.run_json_command(CoreCommand::OrganizeLiterary(parsed.into()))
    }

    pub(super) fn tool_ungroup_node(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: NodeRefMcpArgs = parse_args(args)?;
        self.run_json_command(CoreCommand::OrganizeLiterary(
            OrganizeLiteraryCommand::Ungroup {
                node_id: parsed.node_id,
            },
        ))
    }

    pub(super) fn tool_update_node(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: UpdateNodeMcpArgs = parse_args(args)?;
        self.run_json_command(CoreCommand::OrganizeLiterary(parsed.into()))
    }

    pub(super) fn tool_merge_with_previous(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: NodeRefMcpArgs = parse_args(args)?;
        self.run_json_command(CoreCommand::OrganizeLiterary(
            OrganizeLiteraryCommand::MergeWithPrevious {
                node_id: parsed.node_id,
            },
        ))
    }

    pub(super) fn tool_split_chapter(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: SplitChapterMcpArgs = parse_args(args)?;
        self.run_json_command(CoreCommand::OrganizeLiterary(parsed.into()))
    }

    pub(super) fn tool_set_explicit_splits(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: SetExplicitSplitsMcpArgs = parse_args(args)?;
        self.run_json_command(CoreCommand::SetPhysicalSplits(PhysicalSplitsCommand::from(
            parsed,
        )))
    }

    pub(super) fn tool_auto_split_books(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: AutoSplitBooksMcpArgs = parse_args(args)?;
        self.run_json_command(CoreCommand::SetPhysicalSplits(PhysicalSplitsCommand::from(
            parsed,
        )))
    }

    pub(super) fn tool_read_chapter(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: ReadChapterArgs = parse_args(args)?;
        self.run_json_command(CoreCommand::ReadChapter(parsed))
    }

    pub(super) fn tool_edit_block(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: EditBlockMcpArgs = parse_args(args)?;
        self.run_json_command(CoreCommand::EditText(EditTextCommand::from(parsed)))
    }

    pub(super) fn tool_delete_blocks(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: DeleteBlocksMcpArgs = parse_args(args)?;
        self.run_json_command(CoreCommand::EditText(EditTextCommand::from(parsed)))
    }

    pub(super) fn tool_replace_text(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: ReplaceTextMcpArgs = parse_args(args)?;
        self.run_json_command(CoreCommand::EditText(EditTextCommand::from(parsed)))
    }

    pub(super) fn tool_smart_typography(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: SmartTypographyMcpArgs = parse_args(args)?;
        self.run_json_command(CoreCommand::EditText(EditTextCommand::from(parsed)))
    }

    pub(super) fn tool_undo(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: HistoryMcpArgs = parse_args(args)?;
        self.run_json_command(
            parsed
                .expected_state_version
                .map_or(CoreCommand::Undo, CoreCommand::UndoAt),
        )
    }

    pub(super) fn tool_redo(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: HistoryMcpArgs = parse_args(args)?;
        self.run_json_command(
            parsed
                .expected_state_version
                .map_or(CoreCommand::Redo, CoreCommand::RedoAt),
        )
    }

    pub(super) fn run_json_command(&mut self, cmd: CoreCommand) -> Result<Value, McpToolError> {
        to_json(self.execute(cmd)?)
    }

    /// Runs one session command, for a tool or a Studio route, and loads the fonts that an edit
    /// brings into the book.
    pub(crate) fn execute(&mut self, cmd: CoreCommand) -> Result<CoreOutput, SessionError> {
        let check_fonts = !self.cjk_fonts_loaded && may_need_cjk_fonts(&cmd);
        let before = self.session.state_version();
        let mut out = self.session.execute(cmd)?;
        if matches!(out, CoreOutput::Undone(_) | CoreOutput::Redone(_)) {
            self.recheck_project_font_families();
        }
        // Load fonts only after a committed edit. Deferring this to the next
        // preview would invalidate the revision just given to the editor.
        if check_fonts
            && self.session.state_version() != before
            && self.ensure_cjk_fonts_if_needed(&[], false)
        {
            let version = self.session.state_version();
            match &mut out {
                CoreOutput::BlockEdited(result) => result.state_version = Some(version),
                CoreOutput::TextReplaced(report) => report.state_version = version,
                CoreOutput::SmartTypography(report) => report.state_version = version,
                _ => {}
            }
        }
        Ok(out)
    }
}
