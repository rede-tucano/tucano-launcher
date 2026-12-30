// Preserve the raw JSON body until Rust has validated the complete envelope.
export function encodeRequest(request: object) {
  return new TextEncoder().encode(JSON.stringify({ request }));
}
