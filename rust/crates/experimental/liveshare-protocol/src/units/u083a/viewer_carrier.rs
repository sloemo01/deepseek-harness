//! Viewer page carrier: options, script generation, and owner-route forwarding rules.

use serde::{Deserialize, Serialize};

/// Page global naming the share one viewer page presents.
pub const LIVESHARE_VIEWER_GLOBAL: &str = "__DSH_LIVESHARE_VIEWER__";

/// Statuses whose definition says the read may be tried again.
pub const CARRIER_RETRY_STATUSES: [u16; 5] = [408, 429, 502, 503, 504];
/// Owner codes meaning a logical stream was lost rather than refused.
pub const CARRIER_STREAM_LOST_CODES: [&str; 2] = ["stream-not-found", "gateway/cancelled"];
/// Page-origin owner routes forwarded through the carrier. This set is explicit and read-only.
pub const FORWARDED_OWNER_ROUTES: [&str; 2] = ["/open-in-app/apps", "/api/present.host"];

/// Share one served viewer page presents.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewerPageTarget {
    /// Public Relay base path every read is posted under; empty at the Relay root.
    pub base_path: String,
    pub share_id: String,
    /// Session the share presents; the page opens it once the session list carries it.
    pub session_id: String,
}

/// Carrier inputs: the page target plus the page's own read budget.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewerCarrierOptions {
    #[serde(flatten)]
    pub target: ViewerPageTarget,
    /// Longest wait for one Relay answer before the read counts as lost.
    pub read_timeout_ms: u64,
}

/// Find `route` at a path-segment boundary, ignoring any Relay base path in front of it.
pub fn segment_offset(pathname: &str, route: &str) -> Option<usize> {
    let mut from = 0;
    loop {
        let at = pathname.get(from..)?.find(route)? + from;
        let next = pathname.as_bytes().get(at + route.len());
        if next.is_none() || next == Some(&b'/') {
            return Some(at);
        }
        from = at + 1;
    }
}

/// Owner path one page request forwards. Only GET requests are forwarded, and
/// prefix-neighbouring paths such as `/api/present.hostile` never match.
pub fn forwarded_route<'a>(pathname: &'a str, method: &str) -> Option<&'a str> {
    if !method.eq_ignore_ascii_case("GET") {
        return None;
    }
    FORWARDED_OWNER_ROUTES
        .iter()
        .find_map(|route| segment_offset(pathname, route).map(|at| &pathname[at..]))
}

/// Allocate stream ids in one page's far-apart window. Pages use random starts so
/// two readers of one share do not replace each other's logical streams.
#[derive(Clone, Debug)]
pub struct ViewerStreamIds {
    next: u32,
}

impl ViewerStreamIds {
    pub fn new(seed: u32) -> Self {
        Self {
            next: seed % 0x7fff_ff00 + 1,
        }
    }
}

impl Iterator for ViewerStreamIds {
    type Item = u32;

    fn next(&mut self) -> Option<Self::Item> {
        let id = self.next;
        self.next = self.next.wrapping_add(1);
        Some(id)
    }
}

/// Browser script implementing the carrier. It is JavaScript, not TypeScript, and
/// intentionally has no module imports because the Relay evaluates it as an inline script.
const INSTALL_VIEWER_CARRIER_SOURCE: &str = r#"function installViewerCarrier(options) {
  const carrierStatus = new Set([408, 429, 502, 503, 504]);
  const carrierCodes = new Set(['stream-not-found', 'gateway/cancelled']);
  const codeShaped = /^[a-z][a-z0-9-]*(?:\/[a-z0-9-]+)*$/u;
  const target = options.shareId === ''
    ? `${options.basePath}/__share/rpc`
    : `${options.basePath}/__share/rpc?shareId=${encodeURIComponent(options.shareId)}`;
  let nextStreamId = (crypto.getRandomValues(new Uint32Array(1))[0] || 0) % 0x7fff_ff00 + 1;
  const isRecord = value => typeof value === 'object' && value !== null && !Array.isArray(value);
  const carrier = message => {
    const error = new Error(message);
    error.dshRemoteStreamFailure = { kind: 'carrier' };
    return error;
  };
  const refusal = answer => {
    if (!isRecord(answer.body)) return {};
    const value = answer.body.error;
    const nested = isRecord(value);
    const code = nested ? value.code : value;
    const message = nested ? value.message : answer.body.message;
    const result = {};
    if (typeof code === 'string' && codeShaped.test(code)) result.code = code;
    if (typeof message === 'string') result.message = message;
    return result;
  };
  const remote = (answer, subject) => {
    const refused = refusal(answer);
    const code = refused.code || 'liveshare/read-refused';
    const message = refused.message || `${subject} refused (HTTP ${String(answer.status)})`;
    const error = new Error(message);
    error.name = code;
    error.dshRemoteStreamFailure = { kind: 'remote', code, details: { status: answer.status } };
    return error;
  };
  const post = async (request, subject, signal) => {
    const timeout = AbortSignal.timeout(options.readTimeoutMs);
    let response;
    try {
      response = await fetch(target, {
        method: 'POST',
        credentials: 'same-origin',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify(request),
        signal: signal === undefined ? timeout : AbortSignal.any([signal, timeout]),
      });
    } catch (error) {
      if (signal && signal.aborted === true) throw error;
      throw carrier(`${subject}: Relay unreachable`);
    }
    const body = await response.json().catch(() => undefined);
    return { status: response.status, body };
  };
  const readable = (answer, subject) => {
    if (answer.status === 200) {
      if (isRecord(answer.body)) return answer.body;
      throw carrier(`${subject}: Relay answered without a body`);
    }
    const code = refusal(answer).code;
    if (answer.status !== 401 && answer.status !== 403
      && (carrierStatus.has(answer.status) || (code !== undefined && carrierCodes.has(code)))) {
      throw carrier(`${subject}: ${code || `HTTP ${String(answer.status)}`}`);
    }
    throw remote(answer, subject);
  };
  const failure = (frame, subject) => {
    const value = frame.failure;
    if (!isRecord(value)) return undefined;
    const code = typeof value.code === 'string' ? value.code : 'liveshare/read-refused';
    const message = typeof value.message === 'string' ? value.message : subject;
    if (carrierCodes.has(code)) return carrier(message);
    const error = new Error(message);
    error.name = code;
    error.dshRemoteStreamFailure = { kind: 'remote', code, details: isRecord(value.details) ? value.details : {} };
    return error;
  };
  const forwardedRoutes = ['/open-in-app/apps', '/api/present.host'];
  const segmentOffset = (pathname, route) => {
    let from = 0;
    for (;;) {
      const at = pathname.indexOf(route, from);
      if (at === -1) return undefined;
      const next = pathname[at + route.length];
      if (next === undefined || next === '/') return at;
      from = at + 1;
    }
  };
  const forwardedRoute = (pathname, method) => {
    if (method !== 'GET') return undefined;
    for (const route of forwardedRoutes) {
      const at = segmentOffset(pathname, route);
      if (at !== undefined) return pathname.slice(at);
    }
    return undefined;
  };
  const forwardRoute = async (path, init) => {
    const body = init && typeof init.body === 'string' ? JSON.parse(init.body) : {};
    const answer = await post({ op: 'call', path, body }, path, init ? init.signal : undefined);
    return new Response(JSON.stringify(answer.body === undefined ? null : answer.body), {
      status: answer.status,
      headers: { 'content-type': 'application/json' },
    });
  };
  const pageFetch = globalThis.fetch;
  const carrierFetch = async (input, init) => {
    let pathname;
    let method = 'GET';
    try {
      const page = globalThis;
      const pageOrigin = page.location && page.location.origin;
      const targetUrl = new URL(input instanceof Request ? input.url : String(input), page.document && page.document.baseURI);
      pathname = pageOrigin !== undefined && targetUrl.origin === pageOrigin ? targetUrl.pathname : undefined;
      method = ((init && init.method) || (input instanceof Request ? input.method : 'GET')).toUpperCase();
    } catch (_) {
      pathname = undefined;
    }
    const path = pathname === undefined ? undefined : forwardedRoute(pathname, method);
    return path === undefined ? await pageFetch.call(globalThis, input, init) : await forwardRoute(path, init);
  };
  globalThis.fetch = carrierFetch;
  const fetchCall = async (input, init) => {
    const pageBase = globalThis.document && globalThis.document.baseURI;
    const pathname = new URL(input instanceof Request ? input.url : input, pageBase).pathname;
    const marker = pathname.lastIndexOf('/api/');
    const path = marker === -1 ? pathname : pathname.slice(marker);
    const body = typeof init.body === 'string' ? JSON.parse(init.body) : undefined;
    const answer = await post({ op: 'call', path, body }, path, init.signal || undefined);
    if (answer.status === 200 && isRecord(answer.body)) return Response.json(answer.body);
    const rpcId = isRecord(body) && typeof body.rpcId === 'string' ? body.rpcId : '';
    const refused = refusal(answer);
    const code = refused.code || 'liveshare/relay-error';
    const message = refused.message || `Relay answered HTTP ${String(answer.status)}`;
    return Response.json({
      type: 'server-response',
      rpcId,
      result: { ok: false, error: { code, message, details: { status: answer.status } } },
    });
  };
  const openStream = (endpoint, payload, signal) => ({
    async *[Symbol.asyncIterator]() {
      const id = nextStreamId++;
      signal.throwIfAborted();
      const cancel = () => {
        void post({ op: 'stream-cancel', id }, endpoint).catch(() => undefined);
      };
      let opened;
      try {
        opened = await post({ op: 'stream-open', id, endpoint, payload }, endpoint, signal);
      } catch (error) {
        if (signal.aborted) cancel();
        throw error;
      }
      if (signal.aborted) {
        cancel();
        signal.throwIfAborted();
      }
      let openedBody;
      try {
        openedBody = readable(opened, endpoint);
      } catch (error) {
        if (opened.status === 200) cancel();
        throw error;
      }
      const refusedOpen = failure(openedBody, endpoint);
      if (refusedOpen !== undefined) throw refusedOpen;
      signal.addEventListener('abort', cancel, { once: true });
      try {
        while (!signal.aborted) {
          const frame = readable(await post({ op: 'stream-next', id }, endpoint, signal), endpoint);
          signal.throwIfAborted();
          const failed = failure(frame, endpoint);
          if (failed !== undefined) throw failed;
          if (frame.end === true) return;
          if (frame.pending === true) continue;
          if (Array.isArray(frame.values)) {
            for (const value of frame.values) {
              signal.throwIfAborted();
              yield value;
            }
            continue;
          }
          yield frame.value;
        }
      } finally {
        signal.removeEventListener('abort', cancel);
        if (!signal.aborted) cancel();
      }
    },
  });
  const page = globalThis;
  page.__DSH_LIVESHARE_VIEWER__ = { basePath: options.basePath, shareId: options.shareId, sessionId: options.sessionId };
  page.__DSH_TRANSPORT__ = { fetch: fetchCall, openStream };
}"#;

/// Build the classic inline script the Relay places first in the served viewer document.
///
/// `<` is escaped so no option value can close the surrounding script element.
pub fn viewer_carrier_script(options: &ViewerCarrierOptions) -> String {
    let argument = dsh_prelude::serde_json::to_string(options)
        .unwrap_or_else(|_| "{}".to_owned())
        .replace('<', "\\u003c");
    format!("({INSTALL_VIEWER_CARRIER_SOURCE})({argument});")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forwarded_route_matches_only_segment_boundaries_and_get() {
        assert_eq!(
            forwarded_route("/relay/base/api/present.host/x", "GET"),
            Some("/api/present.host/x")
        );
        assert_eq!(forwarded_route("/api/present.hostile", "GET"), None);
        assert_eq!(forwarded_route("/x/open-in-app/apps-foo", "GET"), None);
        assert_eq!(forwarded_route("/api/present.host", "POST"), None);
    }

    #[test]
    fn script_escapes_script_close_and_embeds_target() {
        let script = viewer_carrier_script(&ViewerCarrierOptions {
            target: ViewerPageTarget {
                base_path: "</script><x".into(),
                share_id: "s</script>".into(),
                session_id: "session".into(),
            },
            read_timeout_ms: 25_000,
        });
        assert!(!script.contains("</script>"));
        assert!(script.contains("\\u003c/script>"));
        assert!(script.contains("__DSH_TRANSPORT__"));
    }
}
