// Disposable Ollama-compatible endpoint for verify_host.sh only. Never store caller text.
import { appendFileSync } from 'node:fs';
const log = process.argv[2];
const server = Bun.serve({
    hostname: '127.0.0.1', port: 0,
    async fetch(request) {
        if (request.method !== 'POST' || new URL(request.url).pathname !== '/api/embed') return new Response(null, { status: 404 });
        const { model, input } = await request.json();
        if (model !== 'sandbox:fixture' || typeof input !== 'string') return new Response(null, { status: 400 });
        const role = input.split(':', 1)[0];
        const offline = input.includes('wharfplank');
        appendFileSync(log, `${role}:${offline ? 'offline' : 'ok'}\n`);
        if (offline) return new Response(null, { status: 500 });
        return Response.json({ model, embeddings: [[1, 0, 0]] });
    },
});
console.log(server.port);
