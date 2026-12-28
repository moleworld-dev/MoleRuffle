package {
    import flash.display.MovieClip;
    import flash.events.Event;
    public class DetachedChild extends MovieClip {
        public function DetachedChild() {
            addFrameScript(0, first);
        }
        private function first():void {
            stop();
            if (parent == null) {
                loaderInfo.sharedEvents.dispatchEvent(new Event("restore"));
            }
        }
    }
}
