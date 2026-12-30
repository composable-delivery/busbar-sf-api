use tracing::{info_span, Instrument};

use crate::error::Result;
use crate::types::*;

impl super::ToolingClient {
    /// Get all active trace flags.
    pub async fn get_trace_flags(&self) -> Result<Vec<TraceFlag>> {
        let span = self.client.config().span(|| info_span!("get_trace_flags"));
        async move {
        self.query_all(
            "SELECT Id, TracedEntityId, LogType, DebugLevelId, StartDate, ExpirationDate FROM TraceFlag"
        ).await
    }
.instrument(span)
.await
    }

    /// Get all debug levels.
    pub async fn get_debug_levels(&self) -> Result<Vec<DebugLevel>> {
        let span = self.client.config().span(|| info_span!("get_debug_levels"));
        async move {
        self.query_all(
            "SELECT Id, DeveloperName, MasterLabel, ApexCode, ApexProfiling, Callout, Database, System, Validation, Visualforce, Workflow FROM DebugLevel"
        ).await
    }
.instrument(span)
.await
    }
}
