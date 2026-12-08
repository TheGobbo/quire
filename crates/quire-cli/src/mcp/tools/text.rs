use serde_json::{Value, json};

use quire_core::command::{
    CoreCommand, CoreOutput, EditTextCommand, EditTextMcpArgs, EmptyArgs, GetVolumeSettingsArgs,
    InspectStructureArgs, OrganizeLiteraryCommand, OrganizeLiteraryMcpArgs, PhysicalSplitsCommand,
    ReadChapterArgs, SetPhysicalSplitsMcpArgs, ToggleNodeExcludedArgs,
};

use crate::mcp::validate::parse_args;
use crate::mcp::{McpServer, McpToolError, to_json};

impl McpServer {
    pub(super) fn tool_inspect_structure(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: InspectStructureArgs = parse_args(args)?;
        match self
            .session
            .execute(CoreCommand::InspectStructure(parsed))?
        {
            CoreOutput::Structure(report) => to_json(report),
            _ => unreachable!(),
        }
    }

    pub(super) fn tool_get_volume_settings(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: GetVolumeSettingsArgs = parse_args(args)?;
        match self
            .session
            .execute(CoreCommand::GetVolumeSettings(parsed))?
        {
            CoreOutput::VolumeSettings(view) => to_json(*view),
            _ => unreachable!(),
        }
    }

    pub(super) fn tool_organize_literary(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: OrganizeLiteraryMcpArgs = parse_args(args)?;
        let cmd = OrganizeLiteraryCommand::try_from(parsed)?;
        match self.session.execute(CoreCommand::OrganizeLiterary(cmd))? {
            CoreOutput::LiteraryGrouped { created_node_id } => {
                Ok(json!({ "created_node_id": created_node_id.0 }))
            }
            CoreOutput::LiteraryUngrouped {
                node_id,
                restored_children,
            } => Ok(json!({
                "ungrouped": node_id.0,
                "restored_children": restored_children
            })),
            CoreOutput::LiteraryUpdated { node_id } => Ok(json!({ "updated": node_id.0 })),
            CoreOutput::LiteraryMerged(report) => to_json(report),
            CoreOutput::LiterarySplit(report) => to_json(report),
            _ => unreachable!(),
        }
    }

    pub(super) fn tool_set_physical_splits(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: SetPhysicalSplitsMcpArgs = parse_args(args)?;
        let cmd = PhysicalSplitsCommand::try_from(parsed)?;
        match self.session.execute(CoreCommand::SetPhysicalSplits(cmd))? {
            CoreOutput::PhysicalSplits(summary) => to_json(summary),
            CoreOutput::PhysicalSplitsPreview(report) => to_json(report),
            _ => unreachable!(),
        }
    }

    pub(super) fn tool_toggle_node_excluded(
        &mut self,
        args: &Value,
    ) -> Result<Value, McpToolError> {
        let parsed: ToggleNodeExcludedArgs = parse_args(args)?;
        match self
            .session
            .execute(CoreCommand::ToggleNodeExcluded(parsed))?
        {
            CoreOutput::ToggleExcluded(report) => to_json(report),
            _ => unreachable!(),
        }
    }

    pub(super) fn tool_read_chapter(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: ReadChapterArgs = parse_args(args)?;
        match self.session.execute(CoreCommand::ReadChapter(parsed))? {
            CoreOutput::Chapter(view) => to_json(view),
            _ => unreachable!(),
        }
    }

    pub(super) fn tool_edit_text(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let parsed: EditTextMcpArgs = parse_args(args)?;
        let cmd = EditTextCommand::try_from(parsed)?;
        match self.session.execute(CoreCommand::EditText(cmd))? {
            CoreOutput::BlockEdited(res) => {
                let mut out = json!({ "ok": true, "changed": res.changed });
                if !res.warnings.is_empty()
                    && let Some(obj) = out.as_object_mut()
                {
                    obj.insert("warnings".into(), json!(res.warnings));
                }
                Ok(out)
            }
            CoreOutput::BlockDeleted => Ok(json!({ "ok": true })),
            CoreOutput::BlocksDeleted { deleted } => Ok(json!({ "deleted": deleted })),
            CoreOutput::TextReplaced(report) => to_json(report),
            CoreOutput::SmartTypography(report) => to_json(report),
            _ => unreachable!(),
        }
    }

    pub(super) fn tool_undo(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let _: EmptyArgs = parse_args(args)?;
        match self.session.execute(CoreCommand::Undo)? {
            CoreOutput::Undone(report) => to_json(report),
            _ => unreachable!(),
        }
    }

    pub(super) fn tool_redo(&mut self, args: &Value) -> Result<Value, McpToolError> {
        let _: EmptyArgs = parse_args(args)?;
        match self.session.execute(CoreCommand::Redo)? {
            CoreOutput::Redone(report) => to_json(report),
            _ => unreachable!(),
        }
    }
}
