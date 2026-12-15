import { createContext, useContext } from "react";

/**
 * A request from the wizard to the review step to show the rows that still
 * have errors, made when Continue is pressed while some remain. `nonce` grows
 * with each request so the same request twice still applies.
 */
export interface ReviewFocusRequest {
  nonce: number;
}

export const ReviewFocusContext = createContext<ReviewFocusRequest | null>(null);

export function useReviewFocusRequest() {
  return useContext(ReviewFocusContext);
}
