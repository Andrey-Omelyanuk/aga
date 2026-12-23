import type { ChatArtifact } from '@/models/chat';

/** Артефакты сообщения из детали чата (`message.artifacts`), свёрнутые по
 *  названию. Итог агента рантайм прикладывает к ответу тем же текстом — такой
 *  артефакт повторил бы сообщение, и его не показываем. */
export const Artifacts = ({ items, body }: { items?: ChatArtifact[]; body: string }) => {
  const shown = (items ?? []).filter((a) => a.content && a.content.trim() !== body.trim());
  return (
    <>
      {shown.map((art, i) => (
        <details
          key={i}
          data-testid="artifact"
          className="mt-2 overflow-hidden rounded-lg border border-border text-sm"
        >
          <summary className="cursor-pointer px-3 py-1.5 hover:bg-muted/50">
            {art.title || art.kind}
          </summary>
          <pre className="max-h-96 overflow-auto whitespace-pre-wrap break-words border-t border-border bg-muted/50 px-3 py-2 text-xs">
            {art.content}
          </pre>
        </details>
      ))}
    </>
  );
};
