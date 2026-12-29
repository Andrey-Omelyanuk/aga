import { memo, useMemo } from 'react';
import ReactMarkdown, { type Components } from 'react-markdown';
import remarkGfm from 'remark-gfm';
import rehypeHighlight from 'rehype-highlight';

interface MdNode {
  type: string;
  value?: string;
  children?: MdNode[];
  data?: Record<string, unknown>;
}

const MENTION = /@[\p{L}\p{N}_.-]+/gu;

/** Текст узла: перенос строки остаётся переносом (в чате его ставят
 *  намеренно), `@имя` из `names` — выделенным упоминанием. */
function splitText(value: string, names: Set<string>): MdNode[] {
  const out: MdNode[] = [];
  value.split('\n').forEach((line, i) => {
    if (i > 0) out.push({ type: 'break' });
    let from = 0;
    for (const match of line.matchAll(MENTION)) {
      // Точка в конце — знак препинания, а не часть имени.
      const mention = match[0].replace(/[.-]+$/, '');
      if (!names.has(mention.slice(1).toLowerCase())) continue;
      if (match.index > from) out.push({ type: 'text', value: line.slice(from, match.index) });
      out.push({
        type: 'mention',
        data: { hName: 'span', hProperties: { className: 'mention' } },
        children: [{ type: 'text', value: mention }],
      });
      from = match.index + mention.length;
    }
    if (from < line.length) out.push({ type: 'text', value: line.slice(from) });
  });
  return out;
}

function transform(node: MdNode, names: Set<string>): void {
  if (!node.children) return;
  node.children = node.children.flatMap((child) => {
    if (child.type === 'text') return splitText(child.value ?? '', names);
    transform(child, names);
    return [child];
  });
}

const components: Components = {
  a: ({ node: _node, ...props }) => <a {...props} target="_blank" rel="noreferrer" />,
  // Картинка по чужому адресу загрузилась бы сама — так текст агента мог бы
  // унести данные в её адресе. Показываем ссылкой: откроет человек.
  img: ({ src, alt }) => (
    <a href={typeof src === 'string' ? src : undefined} target="_blank" rel="noreferrer">
      {alt || String(src ?? '')}
    </a>
  ),
};

export interface MessageTextProps {
  body: string;
  /** Имена, упоминания которых выделяются: участники и общие обращения. */
  names: string[];
}

/** Текст сообщения: markdown (GFM), код с подсветкой, упоминания. */
export const MessageText = memo(function MessageText({ body, names }: MessageTextProps) {
  const plugins = useMemo(() => {
    const known = new Set(names.map((n) => n.toLowerCase()));
    return [remarkGfm, () => (tree: unknown) => transform(tree as MdNode, known)];
  }, [names]);
  return (
    <div className="chat-md">
      <ReactMarkdown
        remarkPlugins={plugins}
        rehypePlugins={[rehypeHighlight]}
        components={components}
      >
        {body}
      </ReactMarkdown>
    </div>
  );
});
