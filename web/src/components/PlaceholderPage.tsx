interface PlaceholderPageProps {
  title: string;
  description: string;
}

/** Stand-in for the feature pages delivered in Tasks 4-7. */
export function PlaceholderPage({ title, description }: PlaceholderPageProps) {
  return (
    <section>
      <h1>{title}</h1>
      <p>{description}</p>
    </section>
  );
}
