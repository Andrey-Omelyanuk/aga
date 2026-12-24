import type { InputHTMLAttributes } from 'react';
import { Input } from '@/components/ui/input';

interface FieldProps extends Omit<InputHTMLAttributes<HTMLInputElement>, 'onChange'> {
  /** Подпись: подсказка в пустом поле и имя для скринридера. */
  label: string;
  value: string;
  onChange: (value: string) => void;
}

/** Текстовое поле с подписью внутри, без отдельного `<label>`. */
export const Field = ({ label, onChange, ...input }: FieldProps) => (
  <Input placeholder={label} aria-label={label} onChange={(e) => onChange(e.target.value)} {...input} />
);
