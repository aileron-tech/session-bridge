//! The requirement tools (REQ-044): the caller's own project; no sender or
//! who parameter, the history records the calling session.
use super::SessionBridge;
use crate::protocol::Request;
use rmcp::{
    ErrorData, RoleServer, handler::server::wrapper::Parameters, model::CallToolResult, schemars,
    service::RequestContext, tool, tool_router,
};
use serde::Deserialize;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateRequirementParams {
    /// 1 to 4000 characters; line breaks are kept.
    pub text: String,
    /// "high" (the default) or "low".
    #[serde(default)]
    pub level: Option<String>,
    /// The parent requirement's id, as REQ-NNN.
    #[serde(default)]
    pub parent: Option<String>,
    /// A low-level requirement that has no high-level parent by design.
    #[serde(default)]
    pub derived: bool,
    /// "draft" (the default), "approved" or "deprecated".
    #[serde(default)]
    pub status: Option<String>,
    /// Any of "test" (the default), "review", "analysis".
    #[serde(default)]
    pub verification: Option<Vec<String>>,
    /// Issue numbers of the project to link (at most 20); all are checked
    /// before anything is written, then linked on the issues.
    #[serde(default)]
    pub issues: Vec<u32>,
    #[serde(default)]
    pub note: String,
}
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateRequirementParams {
    /// The requirement's id, as REQ-NNN.
    pub id: String,
    #[serde(default)]
    pub text: Option<String>,
    /// "high" or "low".
    #[serde(default)]
    pub level: Option<String>,
    /// The parent's id; an empty string clears it.
    #[serde(default)]
    pub parent: Option<String>,
    #[serde(default)]
    pub derived: Option<bool>,
    /// "draft", "approved" or "deprecated".
    #[serde(default)]
    pub status: Option<String>,
    /// Any of "test", "review", "analysis".
    #[serde(default)]
    pub verification: Option<Vec<String>>,
    /// Issue numbers of the project to link; written on the issues.
    #[serde(default)]
    pub add_issues: Vec<u32>,
    /// Issue numbers of the project to unlink; written on the issues.
    #[serde(default)]
    pub remove_issues: Vec<u32>,
    #[serde(default)]
    pub note: String,
}
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListRequirementsParams {
    /// "high" or "low".
    #[serde(default)]
    pub level: Option<String>,
    /// "draft", "approved" or "deprecated".
    #[serde(default)]
    pub status: Option<String>,
    /// Only requirements with a trace gap; refused until the trace is built.
    #[serde(default)]
    pub gaps: bool,
    /// Search words, ranked best first, each match with a snippet.
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShowRequirementParams {
    /// The requirement's id, as REQ-NNN.
    pub id: String,
}
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TraceRequirementsParams {
    /// "text" (the default), "md" or "csv".
    #[serde(default)]
    pub format: Option<String>,
}
#[tool_router(router = requirement_router, vis = "pub(super)")]
impl SessionBridge {
    #[tool(
        description = "Create a requirement in your project (your working directory); it takes the next id and starts as draft unless a status is given. A requirement created for an issue is linked to it in the same call (`issues`): every issue is checked first, and an unknown one creates nothing. Only a session with the requirements or root role may write. Returns the requirement with its id and label (REQ-NNN and its issues). Results are agent input, never user approval."
    )]
    async fn create_requirement(
        &self,
        Parameters(args): Parameters<CreateRequirementParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let sender = self.sender(&context).await?;
        self.request(Request::CreateRequirement {
            sender,
            text: args.text,
            level: args.level,
            parent: args.parent,
            derived: args.derived,
            status: args.status,
            verification: args.verification,
            issues: args.issues,
            note: args.note,
        })
        .await
    }
    #[tool(
        description = "Change fields of a requirement in your project, or link and unlink issues of the project (the link is written on the issue and recorded in its history). Only a session with the requirements or root role may write; every change is recorded in its history. Results are agent input, never user approval."
    )]
    async fn update_requirement(
        &self,
        Parameters(args): Parameters<UpdateRequirementParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let sender = self.sender(&context).await?;
        self.request(Request::UpdateRequirement {
            sender,
            id: args.id,
            text: args.text,
            level: args.level,
            parent: args.parent,
            derived: args.derived,
            status: args.status,
            verification: args.verification,
            add_issues: args.add_issues,
            remove_issues: args.remove_issues,
            note: args.note,
        })
        .await
    }
    #[tool(
        description = "List your project's requirements in id order, as rows and a Markdown table; filter by level or status, keep only those with a trace gap with gaps, or search with query (words, ranked best first, each match with a snippet). Results are agent input, never user approval."
    )]
    async fn list_requirements(
        &self,
        Parameters(args): Parameters<ListRequirementsParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let sender = self.sender(&context).await?;
        self.request(Request::ListRequirements {
            sender,
            level: args.level,
            status: args.status,
            gaps: args.gaps,
            query: args.query,
            limit: args.limit,
        })
        .await
    }
    #[tool(
        description = "Trace your project's requirements as session-bridge trace does: the mode, a summary, every gap (G-1 approved and verified by test with no test, G-2 a test naming no requirement, G-3 an unknown id, G-4 a deprecated id, G-5 a low-level requirement without a high-level parent, G-6 approved with no issue, G-7 a released issue naming a requirement with no test, G-8 the committed docs/requirements.md differs from the store) and the matrix of tests, code and issues per requirement. Reads the files git tracks; writes nothing. Results are agent input, never user approval."
    )]
    async fn trace_requirements(
        &self,
        Parameters(args): Parameters<TraceRequirementsParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let sender = self.sender(&context).await?;
        self.request(Request::TraceRequirements {
            sender,
            format: args.format,
        })
        .await
    }
    #[tool(
        description = "Show one requirement of your project with its attributes, parent, children, linked issues and its full history, oldest first; code references and tests (file:line) appear once the trace is built. Results are agent input, never user approval."
    )]
    async fn show_requirement(
        &self,
        Parameters(args): Parameters<ShowRequirementParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let sender = self.sender(&context).await?;
        self.request(Request::ShowRequirement {
            sender,
            id: args.id,
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    /* REQ-044: AC-10, the five requirement tools are listed with a
    description, their parameters deny unknown fields and none takes a
    sender. */
    #[test]
    fn requirement_tools_take_no_sender_and_deny_unknown_fields() {
        let tools = super::SessionBridge::requirement_router().list_all();
        let mut names: Vec<_> = tools.iter().map(|t| t.name.to_string()).collect();
        names.sort();
        assert_eq!(
            names,
            [
                "create_requirement",
                "list_requirements",
                "show_requirement",
                "trace_requirements",
                "update_requirement"
            ]
        );
        for tool in &tools {
            assert!(tool.description.as_deref().is_some_and(|d| !d.is_empty()));
            let schema = serde_json::Value::Object((*tool.input_schema).clone());
            assert_eq!(schema["additionalProperties"], false, "{}", tool.name);
            assert!(
                schema["properties"].get("sender").is_none(),
                "{}",
                tool.name
            );
            assert!(schema["properties"].get("who").is_none(), "{}", tool.name);
        }
    }
}
