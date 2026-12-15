//! Model Context Protocol (MCP) implementation for Windmill
//!
//! This module provides the MCP server implementation that exposes Windmill scripts,
//! flows, and API endpoints as MCP tools for AI assistants to interact with.

mod auto_generated_endpoints;
mod core;
pub mod external_idp;
mod role_access;
mod session;
mod utils;

// Re-export only what's needed externally
pub mod oauth_server;
pub mod toolsets;
pub use core::{
    add_www_authenticate_header, add_www_authenticate_header_gateway, count_mcp_url,
    extract_and_store_workspace_id, extract_workspace_from_token, list_tools_service,
    reject_token_query_param, setup_mcp_server, toolset_service, McpEndpoint,
};
pub use role_access::runnable_tools_service;
