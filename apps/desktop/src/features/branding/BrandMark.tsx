type BrandMarkProps = {
  className?: string;
};

export function BrandMark({ className }: BrandMarkProps) {
  return (
    <svg
      aria-hidden="true"
      className={className}
      fill="none"
      viewBox="0 0 40 40"
    >
      <path
        d="M29.2 9.1a13.6 13.6 0 1 0 2.7 16.7"
        stroke="currentColor"
        strokeLinecap="round"
        strokeWidth="3.2"
      />
      <path
        d="M15.5 12.6h9v14.3L20 23.5l-4.5 3.4V12.6Z"
        fill="currentColor"
      />
    </svg>
  );
}
