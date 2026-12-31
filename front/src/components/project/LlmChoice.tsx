import { Select } from '@/components/ui/select';
import type { Llm } from '@/models/project';

interface LlmChoiceProps {
  label: string;
  tooltip: string;
  /** Что работает, когда подключение не выбрано. */
  none: string;
  connections: Llm[];
  chosen?: Llm;
  disabled: boolean;
  onChoose: (id: number | null) => void;
}

/** Выбор одного из подключений или никакого. */
export const LlmChoice = ({ label, tooltip, none, connections, chosen, disabled, onChoose }: LlmChoiceProps) => (
  <label className="flex items-center gap-2 text-sm text-muted-foreground" title={tooltip}>
    {label}
    <Select
      className="max-w-56"
      disabled={disabled}
      value={String(chosen?.id ?? '')}
      onChange={(e) => onChoose(e.target.value ? Number(e.target.value) : null)}
    >
      <option value="">{none}</option>
      {connections.map((c) => (
        <option key={c.id} value={String(c.id)}>
          {c.name}
        </option>
      ))}
    </Select>
  </label>
);
