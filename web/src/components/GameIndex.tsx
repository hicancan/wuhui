import './GameIndex.css';
import { useState } from 'react';
import { Button, Input } from '@hicancan/linen-ui';
import { t, Icon } from '../ui';

/** Games form a dense interval. The displayed number and the stored index differ by one. */
export function GameIndex({
  index,
  count,
  choose,
  disabled,
}: {
  index: number;
  count: number;
  choose: (index: number) => void;
  disabled?: boolean;
}) {
  const [editing, edit] = useState<string | null>(null);
  const step = (direction: -1 | 1) => (
    <Button
      className="icon-btn"
      aria-label={t(direction < 0 ? 'review.prev_game' : 'review.next_game')}
      disabled={disabled || index + direction < 0 || index + direction >= count}
      onClick={() => choose(index + direction)}
    >
      <Icon n={direction < 0 ? 'prev' : 'next'} />
    </Button>
  );
  return (
    <div className="game-index">
      {step(-1)}
      <Input
        required
        type="number"
        min="1"
        max={count}
        inputMode="numeric"
        aria-label={t('review.choose')}
        aria-valuetext={t('series.progress', { n: index + 1, total: count })}
        disabled={disabled}
        value={editing ?? index + 1}
        onFocus={(e) => e.currentTarget.select()}
        onChange={(e) => edit(e.currentTarget.value)}
        onKeyDown={(e) => {
          if (e.key === 'Enter') e.currentTarget.blur();
          if (e.key === 'Escape') edit(null);
        }}
        onBlur={(e) => {
          const next = e.currentTarget.valueAsNumber - 1;
          if (e.currentTarget.validity.valid && Number.isInteger(next) && next !== index) choose(next);
          edit(null);
        }}
      />
      <span aria-hidden="true">/ {count}</span>
      {step(1)}
    </div>
  );
}
