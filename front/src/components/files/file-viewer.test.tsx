import { describe, expect, it } from 'vitest';
import { act } from 'react';
import { fileBrowser } from '@/models/files';
import { FileViewer } from '@/components/files/FileViewer';
import { renderLoaded } from '@/test/render';

async function renderViewer() {
  return renderLoaded(<FileViewer />);
}

describe('FileViewer', () => {
  it('показывает текстовый файл с подсветкой синтаксиса по языку его расширения', async () => {
    fileBrowser.currentPath = 'main.rs';
    fileBrowser.content = { contentType: 'text/plain', text: 'fn main() { let x = 1; }' };

    const { container } = await renderViewer();
    const code = container.querySelector('code.hljs');
    expect(code).toBeTruthy();
    expect(code?.innerHTML).toContain('hljs-');
  });

  it('показывает markdown-файл как исходник с подсветкой, а не готовым документом', async () => {
    fileBrowser.currentPath = 'README.md';
    fileBrowser.content = { contentType: 'text/plain', text: '# Заголовок\n\n| a | b |' };

    const { container } = await renderViewer();
    expect(container.textContent).toContain('# Заголовок');
    expect(container.querySelector('h1')).toBeNull();
    expect(container.querySelector('table')).toBeNull();
    expect(container.querySelector('code.hljs')?.innerHTML).toContain('hljs-');
  });

  it('показывает файл с неизвестным расширением без подсветки, обычным текстом', async () => {
    fileBrowser.currentPath = 'file.unknownext';
    fileBrowser.content = { contentType: 'text/plain', text: 'просто текст <b>без подсветки</b>' };

    const { container } = await renderViewer();
    expect(container.textContent).toContain('просто текст <b>без подсветки</b>');
    expect(container.innerHTML).not.toContain('hljs-');
  });

  it('«назад» (телефон) закрывает файл — страница снова показывает дерево', async () => {
    fileBrowser.currentPath = 'main.rs';
    fileBrowser.content = { contentType: 'text/plain', text: 'fn main() {}' };

    const { container } = await renderViewer();
    const back = [...container.querySelectorAll('button')].find((b) =>
      b.textContent?.includes('common.back'),
    );
    expect(back).toBeTruthy();
    await act(async () => back!.click());

    expect(fileBrowser.currentPath).toBeNull();
    expect(fileBrowser.content).toBeNull();
    expect(container.querySelector('code.hljs')).toBeNull();
  });
});