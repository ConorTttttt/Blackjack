/**
 * Runtime shims, imported before anything that pulls in libp2p.
 *
 * libp2p reaches for `Promise.withResolvers`, which landed in Node 22. Peerkit
 * declares no engine floor, so rather than force a Node upgrade the missing
 * primitive is filled in when absent. On Node 22+ this is a no-op.
 */

type Resolvers<T> = {
  promise: Promise<T>;
  resolve: (value: T | PromiseLike<T>) => void;
  reject: (reason?: unknown) => void;
};

const PromiseCtor = Promise as unknown as {
  withResolvers?: <T>() => Resolvers<T>;
};

if (typeof PromiseCtor.withResolvers !== "function") {
  PromiseCtor.withResolvers = function withResolvers<T>(): Resolvers<T> {
    let resolve!: (value: T | PromiseLike<T>) => void;
    let reject!: (reason?: unknown) => void;
    const promise = new Promise<T>((res, rej) => {
      resolve = res;
      reject = rej;
    });
    return { promise, resolve, reject };
  };
}

export {};
