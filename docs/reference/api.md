# REST API

Interactive OpenAPI reference for Hippo’s HTTP surface. Schemas are generated from the same Rust types as the MCP tools — do not edit `openapi.json` by hand.

**Auth:** bearer token. When `server.auth_token` (or `HIPPO_AUTH_TOKEN`) is set, send `Authorization: Bearer <token>` on every route except `/healthz` and `/readyz`. A non-loopback bind requires a token. The daemon accepts a loopback `Host`, the bind host, or `server.allowed_hosts`. Cross-origin browser calls need an entry in `server.cors_origins`.

**Base URL:** `http://127.0.0.1:8765` (local daemon).

<div class="scalar-container">
  <script
    id="api-reference"
    data-url="../openapi.json"
    data-configuration='{"theme":"default","hideModels":false,"defaultHttpClient":{"targetKey":"shell","clientKey":"curl"}}'>
  </script>
  <script src="https://cdn.jsdelivr.net/npm/@scalar/api-reference"></script>
</div>

<style>
  .scalar-container {
    margin: 1rem -0.8rem 0;
    min-height: 70vh;
  }
  /* Let Scalar own the scroll area on the API page */
  .md-typeset .scalar-container {
    font-size: 16px;
  }
</style>
