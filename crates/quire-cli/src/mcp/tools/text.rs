use serde_json::Value;

use quire_core::command::{
    CoreCommand, CoreOutput, EditTextCommand, GetVolumeSettingsArgs, InspectStructureArgs,
    OrganizeLiteraryCommand, PhysicalSplitsCommand, ReadChapterArgs,
};

use crate::mcp::args::{
    AutoSplitBooksMcpArgs, DeleteBlocksMcpArgs, EditBlockMcpArgs, GroupNodesMcpArgs,
    HistoryMcpArgs, NodeRefMcpArgs, ReplaceTextMcpArgs, SetExplicitSplitsMcpArgs,
    SmartTypographyMcpArgs, SplitAtHeadingMcpArgs, UpdateNodeMcpArgs,
};
use crate::mcp::validate::parse_args;
use crate::mcp::{McpServer, McpToolError, to_json};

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

    pub(super) fn tool_split_chapter_at_heading(
        &mut self,
        args: &Value,
    ) -> Result<Value, McpToolError> {
        let parsed: SplitAtHeadingMcpArgs = parse_args(args)?;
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

    /// Runs a command whose `CoreOutput` serializes to the tool's JSON result unchanged.
    pub(super) fn run_json_command(&mut self, cmd: CoreCommand) -> Result<Value, McpToolError> {
        let out: CoreOutput = self.session.execute(cmd)?;
        to_json(out)
    }
}
