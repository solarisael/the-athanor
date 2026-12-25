import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { resolve, relative, sep } from 'node:path';
import ts from 'typescript';

// Follow actual module resolution, including type-only imports and barrel exports.
const options: ts.CompilerOptions = { moduleResolution: ts.ModuleResolutionKind.Bundler };
const root = resolve('adapters');

for (const file of readdirSync(root, { recursive: true, encoding: 'utf8' })) {
    if (!file.endsWith('.ts')) continue;

    const owner = file.split(sep)[0];
    const path = resolve(root, file);
    const text = readFileSync(path, 'utf8');

    for (const spec of ts.preProcessFile(text, true, true).importedFiles) {
        const imported = ts.resolveModuleName(spec.fileName, path, options, ts.sys).resolvedModule;

        if (!imported || imported.isExternalLibraryImport) continue;
        if (imported.resolvedFileName === resolve('package.json')) continue;

        const peer = relative(root, imported.resolvedFileName).split(sep)[0];

        if (peer !== owner && peer !== 'core') {
            throw new Error(`${file}: peer dependency ${spec.fileName}`);
        }
    }
}

for (const old of ['gui-leptos-trial', 'gui-prototype/serve.ts', 'pulse/serve.ts']) {
    if (existsSync(old)) throw new Error(`duplicate Pulse surface: ${old}`);
}

for (const dir of ['adapters', 'pulse', 'crates/pulse-proxy/src']) {
    for (const file of readdirSync(dir, { recursive: true, encoding: 'utf8' })) {
        if (!/\.(ts|js|rs|html|css)$/.test(file)) continue;

        const text = readFileSync(resolve(dir, file), 'utf8');

        if (/[a-z]:[\\/]+Users[\\/]/i.test(text)) throw new Error(`${file}: Windows user path`);
        if (dir === 'pulse' && !file.startsWith('tests') && /\.innerHTML\s*=|insertAdjacentHTML|ATHANOR_TOKEN/.test(text)) {
            throw new Error(`${file}: unsafe browser boundary`);
        }
    }
}
console.log('Door dependency and browser boundaries passed');
