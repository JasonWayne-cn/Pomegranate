/** archify 浏览器 shim：node:async_hooks（最小 AsyncLocalStorage 实现） */
export class AsyncLocalStorage {
  constructor() {
    this._store = undefined;
  }

  getStore() {
    return this._store;
  }

  run(store, callback, ...args) {
    const previous = this._store;
    this._store = store;
    try {
      return callback(...args);
    } finally {
      this._store = previous;
    }
  }

  enterWith(store) {
    this._store = store;
  }

  disable() {
    this._store = undefined;
  }
}

export default { AsyncLocalStorage };
