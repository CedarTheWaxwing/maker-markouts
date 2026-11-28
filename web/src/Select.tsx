import { useEffect, useId, useRef, useState } from 'react'

export function Select({
  label,
  value,
  options,
  onChange,
}: {
  label: string
  value: string
  options: string[]
  onChange: (value: string) => void
}) {
  const [open, setOpen] = useState(false)
  const root = useRef<HTMLDivElement>(null)
  const listId = useId()

  useEffect(() => {
    if (!open) return
    const onPointer = (e: PointerEvent) => {
      if (root.current && !root.current.contains(e.target as Node)) setOpen(false)
    }
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setOpen(false)
    }
    document.addEventListener('pointerdown', onPointer)
    document.addEventListener('keydown', onKey)
    return () => {
      document.removeEventListener('pointerdown', onPointer)
      document.removeEventListener('keydown', onKey)
    }
  }, [open])

  return (
    <div className={`picker${open ? ' is-open' : ''}`} ref={root}>
      <span className="picker-label" id={`${listId}-label`}>
        {label}
      </span>
      <div className="picker-control">
        <button
          type="button"
          className="picker-trigger"
          aria-haspopup="listbox"
          aria-expanded={open}
          aria-controls={listId}
          aria-labelledby={`${listId}-label`}
          onClick={() => setOpen((v) => !v)}
        >
          <span className="picker-value">{value}</span>
          <svg className="picker-chevron" viewBox="0 0 10 6" width="8" height="5" aria-hidden="true">
            <path d="M1 1 L5 5 L9 1" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="square" />
          </svg>
        </button>
        {open && (
          <ul className="picker-menu" id={listId} role="listbox" aria-labelledby={`${listId}-label`}>
            {options.map((opt) => (
              <li key={opt} role="presentation">
                <button
                  type="button"
                  role="option"
                  aria-selected={opt === value}
                  className="picker-option"
                  onClick={() => {
                    onChange(opt)
                    setOpen(false)
                  }}
                >
                  {opt}
                </button>
              </li>
            ))}
          </ul>
        )}
      </div>
    </div>
  )
}
