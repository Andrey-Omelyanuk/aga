import { describe, expect, it } from 'vitest';

import { wsUrl } from './endpoints';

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
