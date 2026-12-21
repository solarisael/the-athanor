export interface RetryOptions {
  readonly maxAttempts: number;
  readonly baseDelayMs: number;
  readonly maxJitterMs: number;
  readonly isRetryable: (error: unknown) => boolean;
  readonly sleep?: (ms: number) => Promise<void>;
  readonly random?: () => number;
}

function defaultSleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

export async function withBoundedRetry<T>(
  operation: (attempt: number) => Promise<T>,
  options: RetryOptions,
): Promise<T> {
  if (!Number.isInteger(options.maxAttempts) || options.maxAttempts < 1) {
    throw new RangeError("maxAttempts must be a positive integer");
  }
  if (options.baseDelayMs < 0 || options.maxJitterMs < 0) {
    throw new RangeError("Retry delays must be non-negative");
  }

  const sleep = options.sleep ?? defaultSleep;
  const random = options.random ?? Math.random;
  let lastError: unknown;

  for (let attempt = 1; attempt <= options.maxAttempts; attempt++) {
    try {
      return await operation(attempt);
    } catch (error) {
      lastError = error;
      const hasMoreAttempts = attempt < options.maxAttempts;
      if (!hasMoreAttempts || !options.isRetryable(error)) {
        throw error;
      }
      const backoff = options.baseDelayMs * (2 ** (attempt - 1));
      const jitter = Math.floor(Math.min(1, Math.max(0, random())) * options.maxJitterMs);
      await sleep(backoff + jitter);
    }
  }

  throw lastError;
}
