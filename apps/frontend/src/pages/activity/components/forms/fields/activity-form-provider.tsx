import { createContext, useContext, useEffect, type RefObject } from "react";
import { FormProvider, type FieldValues, type FormProviderProps } from "react-hook-form";

export interface OpenActivityForm {
  values: () => string;
  /** Its values when the user first touched it. */
  untouched?: string;
}

/** The form on screen, for the sheet around it to tell whether something was typed. */
export const OpenActivityFormContext = createContext<RefObject<OpenActivityForm | null> | null>(
  null,
);

/** Every activity form's FormProvider: it also gives the sheet around it the form's values. */
export function ActivityFormProvider<TFieldValues extends FieldValues>(
  props: FormProviderProps<TFieldValues>,
) {
  const openForm = useContext(OpenActivityFormContext);
  const { getValues } = props;

  useEffect(() => {
    if (!openForm) return;
    openForm.current = { values: () => JSON.stringify(getValues()) };
    return () => {
      openForm.current = null;
    };
  }, [openForm, getValues]);

  return <FormProvider {...props} />;
}
