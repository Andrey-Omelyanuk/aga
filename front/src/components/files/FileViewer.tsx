import { observer } from 'mobx-react-lite';
import { useTranslation } from 'react-i18next';
import { fileBrowser, langFor } from '@/models/files';
import { Button } from '@/components/ui/button';
import { EmptyState } from '@/components/ui/tabs';
import { highlightText } from '@/utils/highlight';
// Тема токенов hljs: без неё код на тёмном фоне — тёмным текстом (Markdown
// импортирует её же, но на странице файлов его может не быть).
import 'highlight.js/styles/github-dark.css';

export const FileViewer = observer(() => {
  const { t } = useTranslation();
  if (!fileBrowser.currentPath) {
    return (
      <div className="hidden flex-1 md:block">
        <EmptyState>{t('files.openFileHint')}</EmptyState>
      </div>
    );
  }
  const content = fileBrowser.content;
  return (
    <div className="flex min-w-0 flex-1 flex-col bg-background">
      <div className="flex items-center gap-2 border-b border-border px-3 py-2 font-mono text-sm text-muted-foreground sm:px-5 sm:py-3">
        <Button
          variant="ghost"
          size="sm"
          className="-ml-2 shrink-0 font-sans md:hidden"
          onClick={() => fileBrowser.closeFile()}
        >
          ← {t('common.back')}
        </Button>
        <span className="truncate" title={`/${fileBrowser.currentPath}`}>
          📄 /{fileBrowser.currentPath}
        </span>
      </div>
      <div className="flex-1 overflow-auto p-3 sm:p-5">
        {fileBrowser.loading || !content ? (
          <EmptyState>{t('files.loading')}</EmptyState>
        ) : content.objectUrl ? (
          content.contentType.startsWith('image/') ? (
            <img src={content.objectUrl} alt={fileBrowser.currentPath} className="max-w-full rounded-lg" />
          ) : content.contentType.startsWith('video/') ? (
            <video controls src={content.objectUrl} className="max-w-full rounded-lg" />
          ) : (
            <audio controls src={content.objectUrl} />
          )
        ) : content.text !== undefined ? (
          <pre className="m-0 overflow-auto rounded-lg border border-border bg-zinc-900 p-3.5 text-zinc-100">
            <code
              className="hljs"
              dangerouslySetInnerHTML={{
                __html: highlightText(content.text, langFor(fileBrowser.currentPath)),
              }}
            />
          </pre>
        ) : (
          <EmptyState>{t('files.failedToRead')}</EmptyState>
        )}
      </div>
    </div>
  );
});