import { describe, expect, it } from 'vitest';

import { apiBase, wsUrl } from './endpoints';

describe('wsUrl', () => {
  it('uses runtime PUBSUB_ENDPOINT when substituted', () => {
    expect(wsUrl({ protocol: 'https:', port: '' }, 'wss://rt.example.com/connection/websocket')).toBe(
      'wss://rt.example.com/connection/websocket',
    );
  });

  it('falls back to pub-sub.localhost with page port and scheme', () => {
    expect(wsUrl({ protocol: 'http:', port: '8088' }, '<PUBSUB_ENDPOINT>')).toBe(
      'ws://pub-sub.localhost:8088/connection/websocket',
    );
    expect(wsUrl({ protocol: 'http:', port: '' }, '')).toBe(
      'ws://pub-sub.localhost/connection/websocket',
    );
    // На https-странице — wss: браузер не пустит ws с защищённой страницы.
    expect(wsUrl({ protocol: 'https:', port: '' }, undefined)).toBe(
      'wss://pub-sub.localhost/connection/websocket',
    );
  });
});

describe('apiBase', () => {
  it('uses runtime API_ENDPOINT when substituted', () => {
    expect(apiBase({ protocol: 'https:', port: '', hostname: 'aga.example.com' }, 'https://api.example.com')).toBe(
      'https://api.example.com',
    );
  });

  it('falls back to the sibling host with page scheme and port', () => {
    expect(apiBase({ protocol: 'http:', port: '8088', hostname: 'dev.alice.localhost' }, '<API_ENDPOINT>')).toBe(
      'http://api.alice.localhost:8088',
    );
    expect(apiBase({ protocol: 'https:', port: '', hostname: 'dev.example.com' }, '<API_ENDPOINT>')).toBe(
      'https://api.example.com',
    );
  });
});
