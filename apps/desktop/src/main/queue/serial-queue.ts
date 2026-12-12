export class SerialQueue {
  private tail = Promise.resolve();
  private closed = false;

  /** Finish everything already submitted, and refuse new work once shutdown starts. */
  close(operation: () => Promise<void>) {
    const result = this.run(operation);
    this.closed = true;
    return result;
  }

  /** Runs operations one at a time in submission order. */
  run<T>(operation: () => Promise<T> | T): Promise<T> {
    if (this.closed) return Promise.reject(new Error("The queue is closing."));
    const result = this.tail.then(operation, operation);
    this.tail = result.then(
      () => undefined,
      () => undefined,
    );
    return result;
  }
}
