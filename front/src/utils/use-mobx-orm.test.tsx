import { describe, expect, it } from 'vitest';
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { BrowserRouter } from 'react-router-dom';
import { config } from 'mobx-model-ui';
import useMobX_ORM from './useMobX_ORM';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function Probe() {
  useMobX_ORM();
  return null;
}

describe('useMobX_ORM', () => {
  it('URL param set right after a link click lands on the new page, not back on the old one', () => {
    window.history.replaceState({}, '', '/config/projects');
    const container = document.createElement('div');
    document.body.appendChild(container);
    const root = createRoot(container);
    act(() => root.render(<BrowserRouter><Probe /></BrowserRouter>));

    // Переход по ссылке уже в истории, layout ещё не перерисован — и тут
    // ответ запроса выставляет активный проект.
    window.history.pushState({}, '', '/profile');
    act(() => config.UPDATE_SEARCH_PARAMS(new URLSearchParams('project=1')));

    expect(window.location.pathname).toBe('/profile');
    expect(window.location.search).toBe('?project=1');
    act(() => root.unmount());
  });
});
