// What Postman's bundle expects from its host: an event bridge, timers and a
// few web APIs. Evaluates to a function that installs them and returns the
// entry points for Rust. `native` never becomes reachable from user scripts.
(function (native) {
  'use strict';
  const { parse, stringify } = JSON;
  // Postman's bundle removes both names.
  const root = globalThis;
  const { ownKeys, getOwnPropertyDescriptor, defineProperty, deleteProperty } = Reflect;
  const define = (name, value) => Object.defineProperty(globalThis, name, {
    value, configurable: true, writable: true, enumerable: false,
  });

  // --- Bridge ---------------------------------------------------------------
  const events = Object.create(null);
  const run = (name, args) => {
    for (const listener of [...(events[name] || [])]) listener.apply(bridge, args);
  };
  const encode = value => {
    try {
      return stringify(value);
    } catch (error) {
      const parents = [];
      return stringify(value, function (key, item) {
        if (typeof item === 'bigint') return String(item);
        if (typeof item !== 'object' || item === null) return item;
        while (parents.length && parents[parents.length - 1] !== this) parents.pop();
        if (parents.includes(item)) return '[Circular]';
        parents.push(item);
        return item;
      });
    }
  };
  const bridge = {
    emit(name, ...args) { run(name, args); },
    dispatch(...args) { native.emit(encode(args)); },
    on(name, listener) {
      if (typeof listener === 'function') (events[name] ||= []).push(listener);
    },
    once(name, listener) {
      const wrapper = (...args) => { bridge.off(name, wrapper); listener.apply(bridge, args); };
      bridge.on(name, wrapper);
    },
    off(name, listener) {
      if (!listener) delete events[name];
      else if (events[name]) events[name] = events[name].filter(other => other !== listener);
    },
  };
  globalThis.bridge = bridge;

  // --- Timers ---------------------------------------------------------------
  const callbacks = new Map();
  const start = (callback, delay, repeat) => {
    if (typeof callback !== 'function') return undefined;
    const id = native.startTimer(Math.min(Math.max(Number(delay) || 0, 0), 2 ** 31), repeat);
    callbacks.set(id, { callback, repeat });
    return id;
  };
  const stop = id => { if (callbacks.delete(id)) native.stopTimer(id); };
  define('setTimeout', (callback, delay) => start(callback, delay, false));
  define('setInterval', (callback, delay) => start(callback, delay, true));
  define('setImmediate', callback => start(callback, 0, false));
  define('clearTimeout', stop);
  define('clearInterval', stop);
  define('clearImmediate', stop);
  if (typeof queueMicrotask === 'undefined') {
    define('queueMicrotask', callback => { Promise.resolve().then(callback); });
  }

  // --- Text and binary --------------------------------------------------------
  const bytesOf = data => {
    if (data instanceof ArrayBuffer) return new Uint8Array(data);
    if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
    throw new TypeError('expected an ArrayBuffer or a view of one');
  };
  class TextEncoder {
    get encoding() { return 'utf-8'; }
    encode(text = '') { return native.encodeUtf8(String(text)); }
  }
  class TextDecoder {
    constructor(label = 'utf-8') {
      if (!/^utf-?8$/i.test(String(label).trim())) throw new RangeError(`unsupported encoding: ${label}`);
    }
    get encoding() { return 'utf-8'; }
    decode(data) {
      return data === undefined ? '' : native.decodeUtf8(bytesOf(data).slice()).replace(/^\ufeff/, '');
    }
  }
  define('TextEncoder', TextEncoder);
  define('TextDecoder', TextDecoder);

  const alphabet = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
  define('btoa', input => {
    const text = String(input);
    let out = '';
    for (let i = 0; i < text.length; i += 3) {
      const codes = [text.charCodeAt(i), text.charCodeAt(i + 1), text.charCodeAt(i + 2)];
      if (codes.some(code => code > 255)) throw new Error('btoa: the string contains characters outside Latin1');
      const bits = (codes[0] << 16) | ((codes[1] || 0) << 8) | (codes[2] || 0);
      out += alphabet[bits >> 18] + alphabet[(bits >> 12) & 63]
        + (i + 1 < text.length ? alphabet[(bits >> 6) & 63] : '=')
        + (i + 2 < text.length ? alphabet[bits & 63] : '=');
    }
    return out;
  });
  define('atob', input => {
    const text = String(input).replace(/[\t\n\f\r ]/g, '').replace(/={1,2}$/, '');
    if (text.length % 4 === 1 || /[^A-Za-z0-9+/]/.test(text)) throw new Error('atob: invalid base64');
    let out = '', bits = 0, count = 0;
    for (const character of text) {
      bits = (bits << 6) | alphabet.indexOf(character);
      count += 6;
      if (count >= 8) { count -= 8; out += String.fromCharCode((bits >> count) & 255); }
    }
    return out;
  });

  class Blob {
    #bytes;
    constructor(parts = [], options = {}) {
      const chunks = [...parts].map(part => part instanceof Blob ? part.#bytes
        : typeof part === 'object' && part !== null && (part instanceof ArrayBuffer || ArrayBuffer.isView(part))
          ? bytesOf(part).slice() : native.encodeUtf8(String(part)));
      this.#bytes = new Uint8Array(chunks.reduce((size, chunk) => size + chunk.length, 0));
      let at = 0;
      for (const chunk of chunks) { this.#bytes.set(chunk, at); at += chunk.length; }
      Object.defineProperty(this, 'type', { value: String(options.type ?? '').toLowerCase() });
    }
    get size() { return this.#bytes.length; }
    async arrayBuffer() { return this.#bytes.slice().buffer; }
    async text() { return native.decodeUtf8(this.#bytes); }
    slice(from, to, type) { return new Blob([this.#bytes.slice(from, to)], { type }); }
  }
  class File extends Blob {
    constructor(parts, name, options = {}) {
      super(parts, options);
      Object.defineProperty(this, 'name', { value: String(name) });
      Object.defineProperty(this, 'lastModified', { value: options.lastModified ?? Date.now() });
    }
  }
  define('Blob', Blob);
  define('File', File);

  define('crypto', Object.freeze({
    getRandomValues(array) {
      bytesOf(array).set(native.randomBytes(array.byteLength));
      return array;
    },
    randomUUID() {
      const bytes = native.randomBytes(16);
      bytes[6] = (bytes[6] & 15) | 64;
      bytes[8] = (bytes[8] & 63) | 128;
      return Array.from(bytes, byte => byte.toString(16).padStart(2, '0')).join('')
        .replace(/^(.{8})(.{4})(.{4})(.{4})/, '$1-$2-$3-$4-');
    },
  }));

  define('structuredClone', input => {
    const seen = new Map();
    const clone = value => {
      if (typeof value === 'function' || typeof value === 'symbol') {
        throw new TypeError('structuredClone: the value cannot be cloned');
      }
      if (typeof value !== 'object' || value === null) return value;
      if (seen.has(value)) return seen.get(value);
      const keep = copy => { seen.set(value, copy); return copy; };
      if (value instanceof Date) return keep(new Date(value));
      if (value instanceof RegExp) return keep(new RegExp(value));
      if (value instanceof ArrayBuffer) return keep(value.slice(0));
      if (ArrayBuffer.isView(value) && !(value instanceof DataView)) return keep(value.slice());
      if (value instanceof Map) {
        const copy = keep(new Map());
        value.forEach((item, key) => copy.set(clone(key), clone(item)));
        return copy;
      }
      if (value instanceof Set) {
        const copy = keep(new Set());
        value.forEach(item => copy.add(clone(item)));
        return copy;
      }
      if (value instanceof Error) {
        return keep(Object.assign(new Error(value.message), { name: value.name, stack: value.stack }));
      }
      const copy = keep(Array.isArray(value) ? [] : {});
      for (const key of Object.keys(value)) copy[key] = clone(value[key]);
      return copy;
    };
    return clone(input);
  });

  // --- URL --------------------------------------------------------------------
  const formEncode = text => encodeURIComponent(text)
    .replace(/%20/g, '+').replace(/[!'()~]/g, c => '%' + c.charCodeAt(0).toString(16).toUpperCase());
  const formDecode = text => native.decodeForm(text);
  class URLSearchParams {
    #list = [];
    #changed = () => {};
    constructor(init = '') {
      if (typeof init === 'object' && init !== null) {
        const pairs = typeof init[Symbol.iterator] === 'function' ? init : Object.entries(init);
        for (const [key, value] of pairs) this.#list.push([String(key), String(value)]);
      } else {
        this.#read(String(init));
      }
    }
    #read(text) {
      this.#list = text.replace(/^\?/, '').split('&').filter(Boolean).map(pair => {
        const at = pair.indexOf('=');
        return at < 0 ? [formDecode(pair), ''] : [formDecode(pair.slice(0, at)), formDecode(pair.slice(at + 1))];
      });
    }
    static _linked(text, changed) {
      const params = new URLSearchParams(text);
      params.#changed = changed;
      return { params, refresh: next => params.#read(next) };
    }
    get size() { return this.#list.length; }
    append(key, value) { this.#list.push([String(key), String(value)]); this.#changed(); }
    delete(key) { this.#list = this.#list.filter(pair => pair[0] !== String(key)); this.#changed(); }
    get(key) { const pair = this.#list.find(item => item[0] === String(key)); return pair ? pair[1] : null; }
    getAll(key) { return this.#list.filter(pair => pair[0] === String(key)).map(pair => pair[1]); }
    has(key) { return this.#list.some(pair => pair[0] === String(key)); }
    set(key, value) {
      const first = this.#list.find(pair => pair[0] === String(key));
      if (!first) return this.append(key, value);
      first[1] = String(value);
      this.#list = this.#list.filter(pair => pair === first || pair[0] !== String(key));
      this.#changed();
    }
    sort() { this.#list.sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0)); this.#changed(); }
    forEach(callback, self) { for (const [key, value] of this) callback.call(self, value, key, this); }
    *entries() { for (const [key, value] of this.#list) yield [key, value]; }
    *keys() { for (const [key] of this.#list) yield key; }
    *values() { for (const [, value] of this.#list) yield value; }
    [Symbol.iterator]() { return this.entries(); }
    toString() { return this.#list.map(([key, value]) => `${formEncode(key)}=${formEncode(value)}`).join('&'); }
  }
  const linked = URLSearchParams._linked;
  delete URLSearchParams._linked;
  class URL {
    #parts;
    #query;
    constructor(input, base) {
      const parts = native.parseUrl(String(input), base === undefined ? undefined : String(base));
      if (!parts) throw new TypeError(`Invalid URL: ${input}`);
      this.#parts = parse(parts);
      this.#query = linked(this.#parts.search, () => this.#set('search', this.searchParams.toString()));
    }
    static canParse(input, base) {
      return Boolean(native.parseUrl(String(input), base === undefined ? undefined : String(base)));
    }
    #set(name, value) {
      const parts = native.changeUrl(this.#parts.href, name, String(value));
      if (parts) this.#parts = parse(parts);
    }
    get searchParams() { return this.#query.params; }
    get origin() { return this.#parts.origin; }
    toString() { return this.#parts.href; }
    toJSON() { return this.#parts.href; }
    static {
      for (const name of ['href', 'protocol', 'username', 'password', 'host', 'hostname', 'port', 'pathname', 'search', 'hash']) {
        Object.defineProperty(this.prototype, name, {
          configurable: true,
          enumerable: true,
          get() { return this.#parts[name]; },
          set(value) {
            if (name === 'href' && !URL.canParse(value)) throw new TypeError(`Invalid URL: ${value}`);
            this.#set(name, value);
            if (name === 'href' || name === 'search') this.#query.refresh(this.#parts.search);
          },
        });
      }
    }
  }
  define('URLSearchParams', URLSearchParams);
  define('URL', URL);

  // Assigning to an undeclared name creates a global that later scripts see.
  // Each user of a shared engine gets their own.
  let own;
  let user = 0;
  const away = new Map();
  const switchUser = next => {
    own ??= new Set(ownKeys(root));
    if (next === user && user) return;
    const taken = [];
    for (const name of ownKeys(root)) {
      if (own.has(name)) continue;
      const property = getOwnPropertyDescriptor(root, name);
      if (deleteProperty(root, name)) taken.push([name, property]);
    }
    if (user && taken.length) away.set(user, taken);
    for (const [name, property] of away.get(next) ?? []) defineProperty(root, name, property);
    away.delete(next);
    user = next;
  };
  const forget = gone => {
    if (gone === user) switchUser(0);
    away.delete(gone);
  };

  return [
    forget,
    switchUser,
    message => { const [name, ...args] = parse(message); run(name, args); },
    id => {
      const timer = callbacks.get(id);
      if (!timer) return;
      if (!timer.repeat) callbacks.delete(id);
      timer.callback();
    },
  ];
})
