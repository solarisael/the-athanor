import { realpathSync } from 'node:fs';

// Never let a test inherit the operator's installed House credentials.
const env = process.env;

if (env.SANDBOX_URL || env.SANDBOX_TOKEN || env.ATHANOR_URL || env.ATHANOR_TOKEN) {
    if (!env.SANDBOX_DIR || realpathSync(env.SANDBOX_DIR) !== env.HOME?.replace(/\/home$/, '') ||
        !/^http:\/\/127\.0\.0\.1:\d+$/.test(env.SANDBOX_URL ?? '') ||
        !/^[a-f0-9]{64}$/.test(env.SANDBOX_TOKEN ?? '') ||
        env.ATHANOR_URL !== env.SANDBOX_URL || env.ATHANOR_TOKEN !== env.SANDBOX_TOKEN) {
        throw new Error('Run live door tests through substrate/verify_doors.sh');
    }
}
