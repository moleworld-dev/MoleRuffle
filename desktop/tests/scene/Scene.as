package {
    import flash.display.MovieClip;

    public class Scene extends MovieClip {
        public function Scene() {
            graphics.beginFill(0x339966);
            graphics.drawRect(0, 0, 32, 32);
            graphics.endFill();
        }
    }
}
