import { describe, expect, it } from 'vitest';
import { act } from 'react';
import { BrowserRouter } from 'react-router-dom';
import { config } from 'mobx-model-ui';
import useMobX_ORM from './useMobX_ORM';
import { render } from '@/test/render';

function Probe() {
  useMobX_ORM();
  return null;
}

describe('useMobX_ORM', () => {
  it('URL param set right after a link click lands on the new page, not back on the old one', () => {
    window.history.replaceState({}, '', '/config/projects');
    render(<BrowserRouter><Probe /></BrowserRouter>);

    // Переход по ссылке уже в истории, layout ещё не перерисован — и тут
    // ответ запроса выставляет активный проект.
    window.history.pushState({}, '', '/profile');
    act(() => config.UPDATE_SEARCH_PARAMS(new URLSearchParams('project=1')));

    expect(window.location.pathname).toBe('/profile');
    expect(window.location.search).toBe('?project=1');
  });

  it('якорь сообщения не теряется, когда в адрес дописывается проект', () => {
    window.history.replaceState({}, '', '/chat/7#msg-15');
    render(<BrowserRouter><Probe /></BrowserRouter>);
    act(() => config.UPDATE_SEARCH_PARAMS(new URLSearchParams('project=1')));
    expect(window.location.pathname + window.location.search + window.location.hash).toBe(
      '/chat/7?project=1#msg-15',
    );
  });
});
